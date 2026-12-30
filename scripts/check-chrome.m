#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
// Minimal shell for the settings implementation. No browser process or live profile.
static NSString *addressHint;
#include "interface_font.m"
static BOOL darkUI;
static NSColor *accent;
static CGFloat textSize;
static NSView *canvas;
static NSView *root(void) {return nil;}
static NSColor *tileColor(void) {return nil;}
@interface RoamTile : NSView
@property CALayer *target;
@property BOOL blank;
@end
static NSColor *tileBorder(RoamTile *tile) {return nil;}
#include "settings.m"
int main(int argc, char **argv) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        NSString *dir = @(argv[1]);
        snapshot = @{};
        prefs = [RoamSettings new];
        assert(terminalTesting());
        prefs.tabs.selectedSegment = 3;
        [prefs render];
        NSPopUpButton *size = nil;
        for (NSView *v in prefs.list.documentView.subviews)
            if ([v.identifier isEqual:@"size"]) size=(NSPopUpButton *)v;
        assert([size isKindOfClass:NSPopUpButton.class]);
        [size selectItemWithTitle:@"18"];
        [prefs terminalChange:size];
        assert([roam_terminal_config() containsString:@"font-size = 18\n"]);
        assert([terminalValue(@"shell") isEqual:@"Login Shell"]);
        NSString *login = @(getpwuid(getuid())->pw_shell);
        assert([terminalShell() isEqual:login]);
        assert([roam_terminal_environment()[@"SHELL"] isEqual:login]);
        terminalSet(@"shell",@"/bin/bash");
        assert([roam_terminal_config() containsString:@"command = direct:/bin/bash -l\n"]);
        assert([roam_terminal_environment()[@"SHELL"] isEqual:@"/bin/bash"]);
        terminalSet(@"environment",@"ROAM_LOCAL=isolated");
        assert([roam_terminal_environment()[@"ROAM_LOCAL"] isEqual:@"isolated"]);
        assert(![roam_terminal_config() containsString:@"isolated"]);
        assert(requests.count==0);
        terminalReset();
        assert([terminalShell() isEqual:login]);
        assert([roam_terminal_config() containsString:@"font-size = 13\n"]);
        puts("Terminal controls, local environment isolation and reset passed");
        prefs.tabs.selectedSegment = 2;
        prefs.profiles = chromeProfiles(dir);
        assert(prefs.profiles.count == 2);
        assert([prefs.profiles[0][@"name"] isEqual:@"Work"]);
        [prefs render];
        assert(prefs.importHistory.enabled && !prefs.importMarks.enabled);
        [prefs.importHistory performClick:nil];
        assert(!prefs.importButton.enabled);
        [prefs render];
        assert(!prefs.importButton.enabled);
        NSPopUpButton *picker = nil;
        for (NSView *v in [prefs.list.documentView subviews])
            if ([v isKindOfClass:NSPopUpButton.class]) picker = (NSPopUpButton *)v;
        assert(picker.numberOfItems == 2);
        [picker selectItemAtIndex:1];
        [prefs chooseChrome:picker];
        assert(prefs.importMarks.enabled && prefs.importHistory.enabled);
        [prefs.importHistory performClick:nil];
        [prefs.importButton performClick:nil];
        NSDictionary *r=[NSJSONSerialization JSONObjectWithData:[requests.firstObject dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
        assert([r[@"path"] isEqual:[dir stringByAppendingPathComponent:@"Default"]]);
        assert(([r[@"value"] isEqual:@{@"history":@NO,@"bookmarks":@YES}]));
        NSString *state = [dir stringByAppendingPathComponent:@"Local State"];
        [@"invalid" writeToFile:state atomically:YES encoding:NSUTF8StringEncoding error:nil];
        assert([chromeProfiles(dir).firstObject[@"name"] isEqual:@"Default"]);
        NSFileManager *fm = NSFileManager.defaultManager;
        assert([fm removeItemAtPath:[dir stringByAppendingPathComponent:@"Profile 2/History"] error:nil]);
        prefs.profileIndex = 0;
        prefs.profiles = chromeProfiles(dir);
        assert(prefs.profiles.count == 1);
        [prefs render];
        for (NSView *v in [prefs.list.documentView subviews])
            assert(![v isKindOfClass:NSPopUpButton.class]);
        assert([fm removeItemAtPath:[dir stringByAppendingPathComponent:@"Default"] error:nil]);
        assert(chromeProfiles(dir).count == 0);
        puts("Chrome discovery, native selection, checkbox state and import request passed");
    }
}
