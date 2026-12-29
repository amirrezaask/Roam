// Use the bundled family for app text. Leave code and terminal fonts independent.
static NSString *interfaceFont = @"Anthropic Sans";

static NSFont *roamFont(CGFloat size, NSFontWeight weight) {
    if ([interfaceFont isEqual:@"Monospaced"])
        return [NSFont monospacedSystemFontOfSize:size weight:weight];
    if ([interfaceFont isEqual:@"Anthropic Sans"]) {
        NSFontDescriptor *descriptor = [NSFontDescriptor fontDescriptorWithFontAttributes:@{
            NSFontFamilyAttribute: interfaceFont,
            NSFontTraitsAttribute: @{NSFontWeightTrait: @(weight)}
        }];
        NSFont *font = [NSFont fontWithDescriptor:descriptor size:size];
        if ([font.familyName isEqual:interfaceFont]) return font;
    }
    return [NSFont systemFontOfSize:size weight:weight];
}
