// Run off the main thread. Only filesystem entries can supply a profile path.
// Local State provides display names and ordering, never a path to open.
#import <Foundation/Foundation.h>

static NSDictionary *chromeDict(id value) {
    return [value isKindOfClass:NSDictionary.class] ? value : @{};
}

static BOOL chromeFile(NSFileManager *fm, NSString *folder, NSString *name) {
    NSString *path = [folder stringByAppendingPathComponent:name];
    return [[[fm attributesOfItemAtPath:path error:nil] fileType] isEqual:NSFileTypeRegular];
}

static NSArray<NSDictionary *> *chromeProfiles(NSString *root) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSArray *entries = [fm contentsOfDirectoryAtPath:root error:nil];
    if (!entries.count) return @[];
    NSDictionary *metadata = @{};
    NSString *state = [root stringByAppendingPathComponent:@"Local State"];
    if (chromeFile(fm, root, @"Local State") &&
        [fm attributesOfItemAtPath:state error:nil].fileSize <= 16 * 1024 * 1024) {
        NSData *bytes = [NSData dataWithContentsOfFile:state];
        if (bytes.length) {
            NSDictionary *json = chromeDict([NSJSONSerialization JSONObjectWithData:bytes options:0 error:nil]);
            metadata = chromeDict(json[@"profile"]);
        }
    }
    NSDictionary *cache = chromeDict(metadata[@"info_cache"]);
    NSMutableArray *profiles = [NSMutableArray array];
    NSMutableSet *names = [NSMutableSet set];
    for (NSString *key in [entries sortedArrayUsingSelector:@selector(localizedStandardCompare:)]) {
        if ([key hasPrefix:@"."] || [key isEqual:@"Guest Profile"] || [key isEqual:@"System Profile"])
            continue;
        if (![key isEqual:@"Default"] && ![key hasPrefix:@"Profile "] && !cache[key])
            continue;
        NSString *path = [root stringByAppendingPathComponent:key];
        if (![[[fm attributesOfItemAtPath:path error:nil] fileType] isEqual:NSFileTypeDirectory])
            continue;
        BOOL history = chromeFile(fm, path, @"History");
        BOOL bookmarks = chromeFile(fm, path, @"Bookmarks");
        if (!history && !bookmarks) continue;
        NSString *name = chromeDict(cache[key])[@"name"];
        if (![name isKindOfClass:NSString.class] || !name.length) name = key;
        if ([names containsObject:name]) name = [NSString stringWithFormat:@"%@ (%@)", name, key];
        [names addObject:name];
        NSDictionary *profile = @{@"name":name, @"path":path, @"history":@(history), @"bookmarks":@(bookmarks)};
        NSUInteger index = [key isEqual:metadata[@"last_used"]] ? 0 : profiles.count;
        [profiles insertObject:profile atIndex:index];
    }
    return profiles;
}
