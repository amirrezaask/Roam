// Local terminal preferences. This suite is never included in Roam's sync or exports.
#include <stdlib.h>
#include <pwd.h>
#include <unistd.h>
#include <string.h>
extern char **environ;
static NSString *const terminalSuite = @"io.roam.terminal.preferences";
static NSMutableDictionary *terminalTestValues;
static NSDictionary *terminalDefaults(void) {
    return @{
        @"font": @"Menlo", @"size": @13, @"weight": @"Regular", @"ligatures": @YES,
        @"height": @0, @"spacing": @0, @"cursor": @"Bar", @"blink": @YES,
        @"animation": @YES, @"foreground": @"#E5E5E5", @"background": @"#171717",
        @"cursorColor": @"#E5E5E5", @"selection": @"#54585F", @"opacity": @100,
        @"scrollback": @50, @"shell": @"Login Shell", @"startup": @"", @"environment": @"",
        @"paddingX": @8, @"paddingY": @6, @"bell": @NO, @"mouse": @YES,
        @"scroll": @"1", @"webExternal": @NO, @"notify": @NO, @"editor": @""
    };
}
static BOOL terminalTesting(void) {
    if (getenv("XCTestConfigurationFilePath") || getenv("ROAM_TEST")) return YES;
    for (char **e = environ; *e; e++)
        if (!strncmp(*e, "ROAM_CHECK_", sizeof("ROAM_CHECK_") - 1)) return YES;
    return NO;
}
static id terminalValue(NSString *key) {
    id v;
    if (terminalTesting()) {
        if (!terminalTestValues) terminalTestValues = [NSMutableDictionary dictionary];
        v = terminalTestValues[key];
    } else {
        NSUserDefaults *d = [[NSUserDefaults alloc] initWithSuiteName:terminalSuite];
        v = [d objectForKey:key];
    }
    return v ?: terminalDefaults()[key];
}
static void terminalSet(NSString *key, id value) {
    if (!terminalDefaults()[key]) return;
    if (terminalTesting()) {
        if (!terminalTestValues) terminalTestValues = [NSMutableDictionary dictionary];
        if (value) terminalTestValues[key] = value;
        else [terminalTestValues removeObjectForKey:key];
    } else {
        NSUserDefaults *d = [[NSUserDefaults alloc] initWithSuiteName:terminalSuite];
        if (value) [d setObject:value forKey:key];
        else [d removeObjectForKey:key];
    }
}
static BOOL terminalSingleLine(NSString *s) {
    return [s isKindOfClass:NSString.class] &&
        [s rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location == NSNotFound &&
        [s rangeOfCharacterFromSet:NSCharacterSet.newlineCharacterSet].location == NSNotFound;
}
static BOOL terminalFontValid(NSString *s) {
    NSCharacterSet *bad = [[NSCharacterSet characterSetWithCharactersInString:@"#=\"'"] invertedSet];
    return terminalSingleLine(s) && s.length && s.length < 128 &&
        [s rangeOfCharacterFromSet:bad.invertedSet].location == NSNotFound;
}
static BOOL terminalEnvLine(NSString *line, NSString **name, NSString **value) {
    NSRange split = [line rangeOfString:@"="];
    if (split.location == NSNotFound || !split.location || !terminalSingleLine(line)) return NO;
    NSString *key = [line substringToIndex:split.location];
    NSRegularExpression *pattern = [NSRegularExpression regularExpressionWithPattern:@"^[A-Za-z_][A-Za-z0-9_]*$" options:0 error:nil];
    if (![pattern firstMatchInString:key options:0 range:NSMakeRange(0, key.length)]) return NO;
    if (name) *name = key;
    if (value) *value = [line substringFromIndex:split.location + 1];
    return YES;
}
static NSString *terminalShellQuote(NSString *s) {
    return [NSString stringWithFormat:@"'%@'", [s stringByReplacingOccurrencesOfString:@"'" withString:@"'\\''"]];
}
static NSString *terminalChoice(NSString *key, NSArray<NSString *> *allowed, NSString *fallback) {
    id v = terminalValue(key);
    return [allowed containsObject:v] ? v : fallback;
}
static NSInteger terminalNumber(NSString *key, NSInteger min, NSInteger max, NSInteger fallback) {
    id v = terminalValue(key);
    if (![v isKindOfClass:NSNumber.class]) return fallback;
    NSInteger n = [v integerValue];
    return n >= min && n <= max ? n : fallback;
}
static NSString *terminalColor(NSString *key) {
    NSString *v = terminalValue(key);
    NSRegularExpression *pattern = [NSRegularExpression regularExpressionWithPattern:@"^#[0-9a-fA-F]{6}$" options:0 error:nil];
    if ([v isKindOfClass:NSString.class] && [pattern firstMatchInString:v options:0 range:NSMakeRange(0, v.length)]) return v;
    return terminalDefaults()[key];
}
static NSArray<NSString *> *terminalShellChoices(void) {
    return @[@"Login Shell", @"/bin/zsh", @"/bin/bash", @"/bin/sh", @"/opt/homebrew/bin/fish"];
}
static BOOL usableShell(NSString *path) {
    return terminalSingleLine(path) && path.isAbsolutePath &&
        [NSFileManager.defaultManager isExecutableFileAtPath:path];
}
static NSString *terminalShell(void) {
    // M10 supplies a disposable .zshrc and checks zsh prompt markers.
    if (getenv("ROAM_CHECK_M10") && getenv("ROAM_CHECK_URL")) return @"/bin/zsh";
    NSString *choice = terminalChoice(@"shell", terminalShellChoices(), @"Login Shell");
    if (usableShell(choice)) return choice;
    // A Finder launch can omit SHELL. A parent terminal can also override it.
    struct passwd entry, *account = NULL;
    char buffer[16384];
    if (!getpwuid_r(getuid(), &entry, buffer, sizeof(buffer), &account) && account && account->pw_shell) {
        NSString *path = [NSString stringWithUTF8String:account->pw_shell];
        if (usableShell(path)) return path;
    }
    NSString *fallback = NSProcessInfo.processInfo.environment[@"SHELL"];
    return usableShell(fallback) ? fallback : @"/bin/zsh";
}
NSString *roam_terminal_scroll_speed(void) {
    return terminalChoice(@"scroll", @[ @"0.5", @"1", @"2", @"3" ], @"1");
}
NSString *roam_terminal_config(void) {
    NSString *font = terminalValue(@"font");
    if (!terminalFontValid(font)) font = @"Menlo";
    NSString *weight = terminalChoice(@"weight", @[ @"Regular", @"Medium", @"Semibold", @"Bold" ], @"Regular");
    NSString *cursor = terminalChoice(@"cursor", @[ @"Bar", @"Block", @"Underline", @"Hollow" ], @"Bar");
    NSString *shell = terminalShell();
    NSMutableString *s = [NSMutableString stringWithFormat:
        @"font-family = %@\nfont-size = %ld\nfont-style = %@\nfont-feature = %@\nadjust-cell-height = %ld\nadjust-cell-width = %ld\ncursor-style = %@\ncursor-style-blink = %@\nforeground = %@\nbackground = %@\ncursor-color = %@\nselection-background = %@\nbackground-opacity = %.2f\nscrollback-limit = %ld\nwindow-padding-x = %ld\nwindow-padding-y = %ld\nbell-features = %@\nmouse-reporting = %@\nmouse-scroll-multiplier = %@\nshell-integration-features = no-cursor\n",
        font, (long)terminalNumber(@"size", 8, 36, 13), weight,
        [terminalValue(@"ligatures") boolValue] ? @"+calt" : @"-calt",
        (long)terminalNumber(@"height", -4, 16, 0), (long)terminalNumber(@"spacing", -4, 8, 0),
        [cursor isEqual:@"Block"] ? @"block" : [cursor isEqual:@"Underline"] ? @"underline" : [cursor isEqual:@"Hollow"] ? @"block_hollow" : @"bar",
        [terminalValue(@"blink") boolValue] ? @"true" : @"false",
        terminalColor(@"foreground"), terminalColor(@"background"), terminalColor(@"cursorColor"), terminalColor(@"selection"),
        terminalNumber(@"opacity", 20, 100, 100) / 100.0,
        (long)terminalNumber(@"scrollback", 10, 1024, 50) * 1024L * 1024L,
        (long)terminalNumber(@"paddingX", 0, 24, 8), (long)terminalNumber(@"paddingY", 0, 24, 6),
        [terminalValue(@"bell") boolValue] ? @"system,no-attention,no-title" : @"no-system,no-attention,no-title",
        [terminalValue(@"mouse") boolValue] ? @"true" : @"false",
        roam_terminal_scroll_speed()];
    if (![terminalValue(@"animation") boolValue]) [s appendString:@"cursor-style-blink = false\n"];
    NSString *integration = [shell hasSuffix:@"zsh"] ? @"zsh" : [shell hasSuffix:@"bash"] ? @"bash" : [shell hasSuffix:@"fish"] ? @"fish" : @"none";
    [s appendFormat:@"shell-integration = %@\n", integration];
    NSString *startup = terminalValue(@"startup");
    if (terminalSingleLine(startup) && startup.length) {
        // The command is intentionally user-authored shell input. Quote the whole
        // script as one argument so it cannot add Ghostty configuration lines.
        NSString *script = [NSString stringWithFormat:@"%@; exec %@ -l", startup, terminalShellQuote(shell)];
        [s appendFormat:@"command = shell:%@ -lc %@\n", terminalShellQuote(shell), terminalShellQuote(script)];
    } else if ([shell containsString:@" "]) {
        [s appendFormat:@"command = shell:exec %@ -l\n", terminalShellQuote(shell)];
    } else {
        [s appendFormat:@"command = direct:%@ -l\n", shell];
    }
    return s;
}
// The pinned Ghostty embedding API takes environment variables per surface.
NSDictionary<NSString *, NSString *> *roam_terminal_environment(void) {
    NSString *environment = terminalValue(@"environment");
    NSMutableDictionary *result = [NSMutableDictionary dictionary];
    result[@"SHELL"] = terminalShell();
    if ([environment isKindOfClass:NSString.class]) {
        for (NSString *line in [environment componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet]) {
            NSString *key, *value;
            if (terminalEnvLine(line, &key, &value) && value.length)
                result[key] = value;
        }
    }
    return result;
}
NSString *roam_terminal_editor(void) {
    NSString *path = terminalValue(@"editor");
    if (!terminalSingleLine(path) || !path.length || ![path hasPrefix:@"/"] ||
        ![path.pathExtension.lowercaseString isEqual:@"app"]) return nil;
    return path;
}
BOOL roam_terminal_web_external(void) { return [terminalValue(@"webExternal") boolValue]; }
BOOL roam_terminal_notify(void) { return [terminalValue(@"notify") boolValue]; }
static void terminalReset(void) {
    for (NSString *key in terminalDefaults()) terminalSet(key, nil);
}
