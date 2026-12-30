//! Selectable Markdown rendered with native TextKit controls.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBezierPath, NSButton, NSCellImagePosition, NSColor, NSEvent, NSEventModifierFlags, NSFont,
    NSFontAttributeName, NSFontManager, NSFontTraitMask, NSForegroundColorAttributeName, NSImage,
    NSLayoutManager, NSLayoutManagerDelegate, NSLineBreakMode, NSLinkAttributeName,
    NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSPasteboard, NSPasteboardTypeString,
    NSStrikethroughStyleAttributeName, NSTextBlock, NSTextBlockLayer, NSTextBlockValueType,
    NSTextContainer, NSTextDelegate, NSTextStorage, NSTextTable, NSTextTableBlock,
    NSTextTableLayoutAlgorithm, NSTextView, NSTextViewDelegate, NSToolTipAttributeName,
    NSUnderlineStyleAttributeName, NSView, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringMarkdownInterpretedSyntax,
    NSAttributedStringMarkdownParsingOptions, NSInlinePresentationIntent,
    NSInlinePresentationIntentAttributeName, NSMatchingOptions, NSMutableAttributedString,
    NSNumber, NSObject, NSPoint, NSRange, NSRect, NSRectEdge, NSRegularExpression,
    NSRegularExpressionOptions, NSSize, NSString, NSURL, NSValue, ns_string,
};

use super::{agent::AgentButton, font, mtm};

const REGULAR: f64 = 0.0;
const MEDIUM: f64 = 0.23;
const SEMIBOLD: f64 = 0.3;
fn code_key() -> &'static NSString {
    ns_string!("RoamRichCode")
}
fn inline_key() -> &'static NSString {
    ns_string!("RoamRichInlineCode")
}
fn quote_key() -> &'static NSString {
    ns_string!("RoamRichQuote")
}

fn mono(size: f64) -> Retained<NSFont> {
    NSFont::monospacedSystemFontOfSize_weight(size, REGULAR)
}

fn add(out: &NSMutableAttributedString, key: &NSString, value: &AnyObject, range: NSRange) {
    // SAFETY: Each caller supplies the value type required by its attribute key.
    unsafe { out.addAttribute_value_range(key, value, range) };
}

fn plain(s: &str) -> Retained<NSMutableAttributedString> {
    NSMutableAttributedString::initWithString(
        NSMutableAttributedString::alloc(),
        &NSString::from_str(s),
    )
}

fn paragraph(
    spacing: f64,
    line: f64,
    indent: f64,
    first: f64,
    tail: f64,
) -> Retained<NSMutableParagraphStyle> {
    let p = NSMutableParagraphStyle::new();
    p.setParagraphSpacing(spacing);
    p.setLineSpacing(line);
    p.setHeadIndent(indent);
    p.setFirstLineHeadIndent(first);
    p.setTailIndent(-tail);
    p.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    p
}

fn styled(s: &str, f: &NSFont, p: &NSMutableParagraphStyle) -> Retained<NSMutableAttributedString> {
    let out = plain(s);
    let range = NSRange::new(0, out.length());
    if range.length != 0 {
        // SAFETY: AppKit's exported attribute names are initialized.
        unsafe {
            add(&out, NSFontAttributeName, f, range);
            add(
                &out,
                NSForegroundColorAttributeName,
                &NSColor::labelColor(),
                range,
            );
            add(&out, NSParagraphStyleAttributeName, p, range);
        }
    }
    out
}

fn append(out: &NSMutableAttributedString, text: &str, f: &NSFont, p: &NSMutableParagraphStyle) {
    out.appendAttributedString(&styled(text, f, p));
}

thread_local! {
    static REGEXES: RefCell<BTreeMap<&'static str, Retained<NSRegularExpression>>> = const { RefCell::new(BTreeMap::new()) };
}

fn regex(pattern: &'static str) -> Retained<NSRegularExpression> {
    REGEXES.with_borrow_mut(|cache| {
        cache
            .entry(pattern)
            .or_insert_with(|| {
                NSRegularExpression::regularExpressionWithPattern_options_error(
                    &NSString::from_str(pattern),
                    NSRegularExpressionOptions::empty(),
                )
                .expect("valid static regular expression")
            })
            .clone()
    })
}

fn attr_at(
    s: &NSAttributedString,
    key: &NSString,
    i: usize,
) -> (Option<Retained<AnyObject>>, NSRange) {
    let mut range = NSRange::default();
    // SAFETY: i is checked by callers and range points to initialized writable storage.
    let value = unsafe { s.attribute_atIndex_effectiveRange(key, i, &mut range) };
    (value, range)
}

fn url_from_link(link: &AnyObject) -> Option<Retained<NSURL>> {
    // SAFETY: The object is checked against the NSURL class before casting.
    let is_url: bool = unsafe { msg_send![link, isKindOfClass: NSURL::class()] };
    let url = if is_url {
        // SAFETY: NSURL is verified above and the object remains alive during retain.
        Some(
            unsafe { Retained::retain(link as *const AnyObject as *mut NSURL) }
                .expect("non-null URL"),
        )
    } else {
        // SAFETY: Link attributes are either URLs or strings.
        let is_string: bool = unsafe { msg_send![link, isKindOfClass: NSString::class()] };
        if !is_string {
            return None;
        }
        // SAFETY: The class check above establishes the NSString type.
        let string = unsafe { &*(link as *const AnyObject as *const NSString) };
        NSURL::URLWithString(string)
    }?;
    if url.scheme().is_none_or(|s| s.length() == 0)
        && url.host().is_none_or(|s| s.length() == 0)
        && let Some(path) = url.path().filter(|s| s.to_string().starts_with('/'))
    {
        return Some(NSURL::fileURLWithPath(&path));
    }
    Some(url)
}

fn allowed_url(url: &NSURL) -> bool {
    let scheme = url
        .scheme()
        .map(|s| s.to_string().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(scheme.as_str(), "http" | "https")
        || (scheme == "file" && url.host().is_none_or(|s| s.length() == 0))
}

fn inline(s: &str, size: f64, base: &NSFont) -> Retained<NSMutableAttributedString> {
    // Strip image destinations before asking Foundation to parse Markdown.
    let input = NSString::from_str(s);
    let images = regex(r"!\[([^\]]*)\]\([^\n)]*\)");
    let clean = images.stringByReplacingMatchesInString_options_range_withTemplate(
        &input,
        NSMatchingOptions::empty(),
        NSRange::new(0, input.length()),
        ns_string!("$1"),
    );
    let options = NSAttributedStringMarkdownParsingOptions::new();
    options.setInterpretedSyntax(
        NSAttributedStringMarkdownInterpretedSyntax::InlineOnlyPreservingWhitespace,
    );
    let parsed = NSAttributedString::initWithMarkdownString_options_baseURL_error(
        NSAttributedString::alloc(),
        &clean,
        Some(&options),
        None,
    )
    .ok();
    let out = match parsed {
        Some(ref parsed) => NSMutableAttributedString::initWithAttributedString(
            NSMutableAttributedString::alloc(),
            parsed,
        ),
        None => {
            NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &clean)
        }
    };
    let len = out.length();
    if len == 0 {
        return out;
    }
    let all = NSRange::new(0, len);
    // SAFETY: AppKit and Foundation attribute keys have their documented value types.
    unsafe {
        add(&out, NSFontAttributeName, base, all);
        add(
            &out,
            NSForegroundColorAttributeName,
            &NSColor::labelColor(),
            all,
        );
    }
    let mut pos = 0;
    while pos < len {
        // SAFETY: The exported attribute name is initialized by Foundation.
        let (intent, range) =
            unsafe { attr_at(&out, NSInlinePresentationIntentAttributeName, pos) };
        let flags = intent
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .map_or(0, |n| n.unsignedIntegerValue());
        let flags = NSInlinePresentationIntent(flags);
        let mut f = if flags.contains(NSInlinePresentationIntent::Code) {
            add(&out, inline_key(), &NSNumber::numberWithBool(true), range);
            mono(size * 0.94)
        } else {
            // SAFETY: The font is a live Objective-C object.
            unsafe { Retained::retain(base as *const NSFont as *mut NSFont) }
                .expect("non-null font")
        };
        let manager = NSFontManager::sharedFontManager(mtm());
        if flags.contains(NSInlinePresentationIntent::StronglyEmphasized) {
            f = manager.convertFont_toHaveTrait(&f, NSFontTraitMask::BoldFontMask);
        }
        if flags.contains(NSInlinePresentationIntent::Emphasized) {
            f = manager.convertFont_toHaveTrait(&f, NSFontTraitMask::ItalicFontMask);
        }
        // SAFETY: Font and strikethrough attributes use NSFont and NSNumber respectively.
        unsafe {
            add(&out, NSFontAttributeName, &f, range);
            if flags.contains(NSInlinePresentationIntent::Strikethrough) {
                add(
                    &out,
                    NSStrikethroughStyleAttributeName,
                    &NSNumber::numberWithInt(1),
                    range,
                );
            }
        }
        pos = (range.location + range.length).max(pos + 1);
    }
    // Normalize explicit links and remove untrusted schemes.
    let mut links = Vec::new();
    pos = 0;
    while pos < len {
        // SAFETY: The exported attribute name is initialized by AppKit.
        let (link, range) = unsafe { attr_at(&out, NSLinkAttributeName, pos) };
        if let Some(link) = link {
            if let Some(url) = url_from_link(&link) {
                if allowed_url(&url) {
                    links.push((range, url));
                } else {
                    // SAFETY: Removing an attribute over a valid effective range is safe.
                    unsafe { out.removeAttribute_range(NSLinkAttributeName, range) };
                }
            } else {
                // SAFETY: Removing an attribute over a valid effective range is safe.
                unsafe { out.removeAttribute_range(NSLinkAttributeName, range) };
            }
        }
        pos = (range.location + range.length).max(pos + 1);
    }
    let url_regex = regex(r#"(?i)\bhttps?://[^\s<>"`]+"#);
    let string = out.string();
    pos = 0;
    while pos < len {
        let Some(m) = url_regex.firstMatchInString_options_range(
            &string,
            NSMatchingOptions::empty(),
            NSRange::new(pos, len - pos),
        ) else {
            break;
        };
        let mut range = m.range();
        let raw = string.substringWithRange(range).to_string();
        let mut trimmed = raw.as_str();
        while let Some(last) = trimmed.chars().last() {
            let remove = ".,;:!?".contains(last)
                || match last {
                    ')' => trimmed.matches(')').count() > trimmed.matches('(').count(),
                    ']' => trimmed.matches(']').count() > trimmed.matches('[').count(),
                    _ => false,
                };
            if !remove {
                break;
            }
            trimmed = &trimmed[..trimmed.len() - last.len_utf8()];
        }
        range.length = trimmed.encode_utf16().count();
        let mut at = range.location;
        let mut occupied = false;
        while at < range.location + range.length {
            // SAFETY: Attribute names are initialized and at is within the string.
            let (code, code_range) = attr_at(&out, inline_key(), at);
            // SAFETY: AppKit exports the link attribute name and at is within the string.
            let (link, link_range) = unsafe { attr_at(&out, NSLinkAttributeName, at) };
            if code.is_some() || link.is_some() {
                occupied = true;
                break;
            }
            at = (code_range.location + code_range.length)
                .min(link_range.location + link_range.length)
                .max(at + 1);
        }
        if !occupied
            && range.length > 0
            && let Some(url) = NSURL::URLWithString(&NSString::from_str(trimmed))
            && url.host().is_some_and(|h| h.length() > 0)
            && allowed_url(&url)
        {
            links.push((range, url));
        }
        pos = (m.range().location + m.range().length).max(pos + 1);
    }
    for (range, url) in links {
        // SAFETY: Link, color, underline and tooltip values have the expected types.
        unsafe {
            add(&out, NSLinkAttributeName, &url, range);
            add(
                &out,
                NSForegroundColorAttributeName,
                &NSColor::linkColor(),
                range,
            );
            add(
                &out,
                NSUnderlineStyleAttributeName,
                &NSNumber::numberWithInt(1),
                range,
            );
            if let Some(destination) = url.absoluteString() {
                add(&out, NSToolTipAttributeName, &destination, range);
            }
        }
    }
    out
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = if line.ends_with('|') && !line.ends_with("\\|") {
        &line[..line.len() - 1]
    } else {
        line
    };
    let mut result = Vec::new();
    let mut cell = String::new();
    let mut escaped = false;
    let mut code = false;
    for c in line.chars() {
        if escaped {
            cell.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == '`' {
            code = !code;
        }
        if c == '|' && !code {
            result.push(cell.trim().to_owned());
            cell.clear();
        } else {
            cell.push(c);
        }
    }
    if escaped {
        cell.push('\\');
    }
    result.push(cell.trim().to_owned());
    result
}

fn table_rule(line: &str) -> bool {
    line.contains('|')
        && cells(line).iter().all(|cell| {
            let s = cell.replace(':', "");
            s.len() >= 3 && s.bytes().all(|c| c == b'-')
        })
}

fn fence(line: &str) -> Option<(u8, usize)> {
    let c = *line.as_bytes().first()?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let count = line.bytes().take_while(|&b| b == c).count();
    (count >= 3).then_some((c, count))
}

fn highlighted(code: &str, scale: f64, diff: bool) -> Retained<NSMutableAttributedString> {
    let out = plain(code);
    let all = NSRange::new(0, out.length());
    if all.length == 0 {
        return out;
    }
    // SAFETY: The font and foreground color keys accept the corresponding AppKit objects.
    unsafe {
        add(&out, NSFontAttributeName, &mono(12.0 * scale), all);
        add(
            &out,
            NSForegroundColorAttributeName,
            &NSColor::labelColor(),
            all,
        );
    }
    let tokens = regex(
        r#"(?m)(//[^\n]*|#[^\n]*|/\*[\s\S]*?\*/)|("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`[^`]*`)|(\b(?:0x[0-9a-fA-F]+|[0-9]+(?:\.[0-9]+)?)\b)|(\b(?:let|var|const|fn|func|function|class|struct|enum|trait|impl|pub|use|mod|import|from|export|return|if|else|for|while|match|switch|case|break|continue|async|await|try|catch|throw|new|self|this|true|false|null|nil|None|def|in|public|private|static|void|int|type|interface|where|move|mut|as)\b)"#,
    );
    let string = out.string();
    let mut pos = 0;
    while pos < all.length {
        let Some(m) = tokens.firstMatchInString_options_range(
            &string,
            NSMatchingOptions::empty(),
            NSRange::new(pos, all.length - pos),
        ) else {
            break;
        };
        let color = if m.rangeAtIndex(1).length > 0 {
            NSColor::secondaryLabelColor()
        } else if m.rangeAtIndex(2).length > 0 {
            NSColor::systemGreenColor()
        } else if m.rangeAtIndex(3).length > 0 {
            NSColor::systemOrangeColor()
        } else {
            NSColor::systemPurpleColor()
        };
        // SAFETY: Foreground colors are valid values for the color attribute.
        unsafe { add(&out, NSForegroundColorAttributeName, &color, m.range()) };
        pos = (m.range().location + m.range().length).max(pos + 1);
    }
    if diff {
        let mut pos = 0;
        for line in code.split('\n') {
            let color = if line.starts_with('+') {
                Some(NSColor::systemGreenColor())
            } else if line.starts_with('-') {
                Some(NSColor::systemRedColor())
            } else if line.starts_with("@@") {
                Some(NSColor::systemBlueColor())
            } else {
                None
            };
            let len = line.encode_utf16().count();
            if let Some(color) = color.filter(|_| len > 0) {
                // SAFETY: UTF-16 offsets match NSString indices.
                unsafe {
                    add(
                        &out,
                        NSForegroundColorAttributeName,
                        &color,
                        NSRange::new(pos, len),
                    )
                };
            }
            pos += len + 1;
        }
    }
    out
}

fn prose(out: &NSMutableAttributedString, line: &str, scale: f64) {
    let mut trim = line.trim();
    if trim.is_empty() {
        append(
            out,
            "\n",
            &font(7.0 * scale, REGULAR),
            &paragraph(0., 0., 0., 0., 0.),
        );
        return;
    }
    let size = 14.0 * scale;
    let mut f = font(size, REGULAR);
    let mut indent = 0.;
    let mut first = 0.;
    let mut spacing = 2. * scale;
    let mut prefix = String::new();
    let mut quote = 0;
    let heading = trim.bytes().take_while(|&b| b == b'#').count().min(6);
    if heading > 0 && trim.as_bytes().get(heading) == Some(&b' ') {
        trim = trim[heading + 1..].trim();
        f = font(
            (if heading == 1 {
                20.
            } else if heading == 2 {
                17.
            } else {
                15.
            }) * scale,
            SEMIBOLD,
        );
        spacing = 5. * scale;
    } else if trim.starts_with('>') {
        while let Some(rest) = trim.strip_prefix('>') {
            if quote == 6 {
                break;
            }
            quote += 1;
            trim = rest.trim();
        }
        indent = (10. + 14. * quote as f64) * scale;
        first = indent;
    } else {
        let bytes = trim.as_bytes();
        let marker = if matches!(bytes.first(), Some(b'-' | b'*' | b'+')) {
            1
        } else {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits > 0 && matches!(bytes.get(digits), Some(b'.' | b')')) {
                digits + 1
            } else {
                0
            }
        };
        if marker > 0 && bytes.get(marker).is_some_and(|b| b.is_ascii_whitespace()) {
            let leading = line.len() - line.trim_start().len();
            let depth = (leading / 2).min(6) as f64 * 13. * scale;
            prefix = if marker > 1 {
                format!("{}  ", &trim[..marker])
            } else {
                "•  ".into()
            };
            trim = trim[marker..].trim_start();
            for (check, icon) in [("[ ] ", "☐  "), ("[x] ", "☑  "), ("[X] ", "☑  ")] {
                if let Some(rest) = trim.strip_prefix(check) {
                    prefix = icon.into();
                    trim = rest;
                    break;
                }
            }
            first = depth;
            indent = depth + 20. * scale;
        }
    }
    let p = paragraph(spacing, 0., indent, first, 0.);
    p.setMinimumLineHeight(22. * scale);
    let body = inline(trim, size, &f);
    if !prefix.is_empty() {
        let lead = styled(&prefix, &f, &p);
        let len = lead.length();
        // SAFETY: The foreground attribute accepts NSColor.
        unsafe {
            add(
                &lead,
                NSForegroundColorAttributeName,
                &NSColor::secondaryLabelColor(),
                NSRange::new(0, len),
            )
        };
        body.insertAttributedString_atIndex(&lead, 0);
    }
    if body.length() > 0 {
        let all = NSRange::new(0, body.length());
        // SAFETY: A paragraph style and quote depth are valid attribute values.
        unsafe {
            add(&body, NSParagraphStyleAttributeName, &p, all);
            if quote > 0 {
                add(
                    &body,
                    quote_key(),
                    &NSNumber::numberWithUnsignedInteger(quote),
                    all,
                );
            }
        }
    }
    out.appendAttributedString(&body);
    let end = styled("\n", &f, &p);
    if quote > 0 {
        add(
            &end,
            quote_key(),
            &NSNumber::numberWithUnsignedInteger(quote),
            NSRange::new(0, 1),
        );
    }
    out.appendAttributedString(&end);
}

fn measured(s: &NSAttributedString) -> f64 {
    // SAFETY: AppKit adds the size selector to NSAttributedString.
    let size: NSSize = unsafe { msg_send![s, size] };
    size.width
}

fn table(out: &NSMutableAttributedString, lines: &[&str], scale: f64, width: f64) {
    let mut header = cells(lines[0]);
    if header.len() > 1
        && header[0].starts_with("**")
        && header.last().is_some_and(|s| s.ends_with("**"))
    {
        let last = header.len() - 1;
        if !header[0][2..].contains("**") && !header[last][..header[last].len() - 2].contains("**")
        {
            header[0].replace_range(..2, "");
            let length = header[last].len() - 2;
            header[last].truncate(length);
        }
    }
    let columns = header.len();
    if columns == 0 {
        return;
    }
    let size = 13. * scale;
    let padding = 8. * scale;
    let mut minimum = vec![36. * scale; columns];
    let mut desired = minimum.clone();
    for (row, line) in lines.iter().enumerate() {
        if row == 1 {
            continue;
        }
        let row_cells = if row == 0 {
            header.clone()
        } else {
            cells(line)
        };
        let f = font(size, if row == 0 { SEMIBOLD } else { REGULAR });
        for (col, cell) in row_cells.iter().take(columns).enumerate() {
            let rendered = inline(cell, size, &f);
            let string = rendered.string().to_string();
            for word in string.split_whitespace() {
                let w = measured(&styled(word, &f, &paragraph(0., 0., 0., 0., 0.)));
                minimum[col] = minimum[col].max((w + 2. * scale).ceil());
            }
            desired[col] = desired[col].max(measured(&rendered).min(320. * scale));
        }
    }
    let required = padding * columns as f64 + minimum.iter().sum::<f64>();
    if columns > 12 || required + 2. * scale > width {
        if lines.len() == 2 {
            for label in &header {
                prose(out, label, scale);
            }
        }
        for line in lines.iter().skip(2) {
            let row = cells(line);
            for (col, label) in header.iter().enumerate() {
                let value = row.get(col).map_or("", String::as_str);
                if label.is_empty() && value.is_empty() {
                    continue;
                }
                let field = if label.is_empty() {
                    value.to_owned()
                } else {
                    format!("**{label}**: {value}")
                };
                prose(out, &field, scale);
            }
            append(
                out,
                "\n",
                &font(7. * scale, REGULAR),
                &paragraph(0., 0., 0., 0., 0.),
            );
        }
        return;
    }
    let extra = (width - required - 2. * scale).max(0.);
    let demand: f64 = (0..columns)
        .map(|i| (desired[i] - minimum[i]).max(0.))
        .sum();
    let widths: Vec<f64> = (0..columns)
        .map(|i| {
            let need = (desired[i] - minimum[i]).max(0.);
            minimum[i]
                + if demand > 0. {
                    extra.min(demand) * need / demand
                } else {
                    0.
                }
                + (extra - demand).max(0.) / columns as f64
        })
        .collect();
    let tbl = NSTextTable::new();
    tbl.setNumberOfColumns(columns);
    tbl.setLayoutAlgorithm(NSTextTableLayoutAlgorithm::FixedLayoutAlgorithm);
    tbl.setContentWidth_type(100., NSTextBlockValueType::PercentageValueType);
    let mut row = 0;
    for (i, line) in lines.iter().enumerate() {
        if i == 1 {
            continue;
        }
        let row_cells = if i == 0 { header.clone() } else { cells(line) };
        let f = font(size, if row == 0 { SEMIBOLD } else { REGULAR });
        for (col, &column_width) in widths.iter().enumerate() {
            let block =
                NSTextTableBlock::initWithTable_startingRow_rowSpan_startingColumn_columnSpan(
                    NSTextTableBlock::alloc(),
                    &tbl,
                    row,
                    1,
                    col as isize,
                    1,
                );
            block.setContentWidth_type(column_width, NSTextBlockValueType::AbsoluteValueType);
            block.setWidth_type_forLayer(
                padding,
                NSTextBlockValueType::AbsoluteValueType,
                NSTextBlockLayer::Padding,
            );
            block.setWidth_type_forLayer_edge(
                0.,
                NSTextBlockValueType::AbsoluteValueType,
                NSTextBlockLayer::Padding,
                NSRectEdge::MinX,
            );
            if i + 1 < lines.len() {
                block.setWidth_type_forLayer_edge(
                    0.5,
                    NSTextBlockValueType::AbsoluteValueType,
                    NSTextBlockLayer::Border,
                    NSRectEdge::MaxY,
                );
            }
            block.setBorderColor(Some(&NSColor::separatorColor()));
            let p = NSMutableParagraphStyle::new();
            p.setTextBlocks(&NSArray::<NSTextBlock>::from_slice(&[&block]));
            p.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            let cell = row_cells.get(col).map_or("", String::as_str);
            let rendered = inline(cell, size, &f);
            if rendered.length() > 0 {
                // SAFETY: The paragraph style is the correct attribute value.
                unsafe {
                    add(
                        &rendered,
                        NSParagraphStyleAttributeName,
                        &p,
                        NSRange::new(0, rendered.length()),
                    )
                };
            }
            out.appendAttributedString(&rendered);
            append(out, "\n", &f, &p);
        }
        row += 1;
    }
    append(
        out,
        "\n",
        &font(6. * scale, REGULAR),
        &paragraph(0., 0., 0., 0., 0.),
    );
}

struct CodeBlock {
    code: String,
    header: NSRange,
    collapsible: bool,
    expanded: bool,
}

struct State {
    storage: Retained<NSTextStorage>,
    manager: Retained<NSLayoutManager>,
    container: Retained<NSTextContainer>,
    text: Retained<RichText>,
    source: String,
    scale: f64,
    width: f64,
    last_width: f64,
    height: f64,
    has_tables: bool,
    expanded: BTreeSet<usize>,
    blocks: BTreeMap<usize, CodeBlock>,
    buttons: BTreeMap<usize, Retained<NSButton>>,
    open_url: Rc<dyn Fn(String)>,
    height_changed: Rc<dyn Fn()>,
}

define_class!(
    // SAFETY: NSView supports subclassing and the Rust ivars are initialized before init.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<State>>]
    struct RoamRustRichPane;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for RoamRustRichPane {}

    impl RoamRustRichPane {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            if let Some(state) = self.ivars().borrow().as_ref() {
                draw_surfaces(state);
            }
        }

        #[unsafe(method(codeAction:))]
        fn code_action(&self, sender: &NSButton) {
            let tag = sender.tag() as usize;
            let key = tag / 2;
            if tag % 2 == 1 {
                {
                    let mut state = self.ivars().borrow_mut();
                    let Some(state) = state.as_mut() else { return };
                    if !state.expanded.remove(&key) { state.expanded.insert(key); }
                    render(self, state);
                    self.setNeedsLayout(true);
                    self.setNeedsDisplay(true);
                }
                // Release the state borrow before notifying the timeline.
                let callback = self.ivars().borrow().as_ref().map(|state| Rc::clone(&state.height_changed));
                if let Some(callback) = callback { callback(); }
            } else {
                let state = self.ivars().borrow();
                let Some(state) = state.as_ref() else { return };
                let Some(block) = state.blocks.get(&key) else { return };
                let pasteboard = NSPasteboard::generalPasteboard();
                pasteboard.clearContents();
                // SAFETY: AppKit exports the standard plain-text pasteboard type.
                unsafe { pasteboard.setString_forType(&NSString::from_str(&block.code), NSPasteboardTypeString) };
                sender.setToolTip(Some(ns_string!("Copied")));
                // SAFETY: NSButton supports the accessibility label setter.
                unsafe { let _: () = msg_send![sender, setAccessibilityLabel: ns_string!("Copied")]; }
                let check = symbol(ns_string!("checkmark"));
                sender.setImage(check.as_deref());
                // SAFETY: This selector is implemented on this pane and sender remains retained
                // by the delayed perform request until the reset fires.
                unsafe {
                    let _: () = msg_send![NSObject::class(), cancelPreviousPerformRequestsWithTarget: self, selector: sel!(resetCopy:), object: sender];
                    let _: () = msg_send![self, performSelector: sel!(resetCopy:), withObject: sender, afterDelay: 1.5f64];
                }
            }
        }

        #[unsafe(method(resetCopy:))]
        fn reset_copy(&self, sender: &NSButton) {
            sender.setToolTip(Some(ns_string!("Copy code")));
            // SAFETY: NSButton supports the accessibility label setter.
            unsafe { let _: () = msg_send![sender, setAccessibilityLabel: ns_string!("Copy code")]; }
            sender.setImage(symbol(ns_string!("doc.on.doc")).as_deref());
        }
    }

    // SAFETY: These delegate methods use the documented AppKit signatures.
    unsafe impl NSTextDelegate for RoamRustRichPane {}
    unsafe impl NSTextViewDelegate for RoamRustRichPane {
        #[unsafe(method(textView:clickedOnLink:atIndex:))]
        unsafe fn text_view_clicked_on_link_at_index(&self, _view: &NSTextView, link: &AnyObject, _index: usize) -> bool {
            self.open_link(link);
            true
        }
    }
    unsafe impl NSLayoutManagerDelegate for RoamRustRichPane {
        #[unsafe(method(layoutManager:shouldBreakLineByWordBeforeCharacterAtIndex:))]
        fn layout_manager_should_break_line_by_word_before_character_at_index(&self, manager: &NSLayoutManager, index: usize) -> bool {
            should_break_before(manager, index)
        }
    }
);

fn should_break_before(manager: &NSLayoutManager, index: usize) -> bool {
    // SAFETY: The pane owns the text storage throughout the layout manager's lifetime.
    let Some(storage) = (unsafe { manager.textStorage() }) else {
        return true;
    };
    if index == 0 || index >= storage.length() {
        return true;
    }
    let (code, range) = attr_at(&storage, inline_key(), index);
    if code.is_none() || index == range.location {
        return true;
    }
    let previous = storage
        .string()
        .substringWithRange(NSRange::new(index - 1, 1))
        .to_string();
    previous.chars().all(char::is_whitespace)
}

impl RoamRustRichPane {
    fn open_link(&self, link: &AnyObject) {
        let Some(url) = url_from_link(link) else {
            return;
        };
        if !allowed_url(&url) {
            return;
        }
        if url.isFileURL() {
            let urls = NSArray::<NSURL>::from_slice(&[&url]);
            NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
        } else if let Some(destination) = url.absoluteString() {
            let callback = self
                .ivars()
                .borrow()
                .as_ref()
                .map(|state| Rc::clone(&state.open_url));
            if let Some(callback) = callback {
                callback(destination.to_string());
            }
        }
    }
}

define_class!(
    // SAFETY: NSTextView supports subclassing. No additional instance variables are needed.
    #[unsafe(super = NSTextView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct RichText;

    // SAFETY: NSObjectProtocol has no additional requirements.
    unsafe impl NSObjectProtocol for RichText {}

    impl RichText {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            // SAFETY: Forward to NSTextView's implementation.
            let accepted: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm());
            if accepted && let Some(event) = app.currentEvent()
                && event.r#type() == objc2_app_kit::NSEventType::KeyDown && event.keyCode() == 48
            {
                let backwards = event.modifierFlags().contains(NSEventModifierFlags::Shift);
                let len = self.storage_len();
                self.select_link(if backwards { len } else { 0 }, backwards);
            }
            accepted
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let code = event.keyCode();
            if code == 48 {
                let backwards = event.modifierFlags().contains(NSEventModifierFlags::Shift);
                let selected = self.selectedRange();
                let position = if backwards { selected.location } else { selected.location + selected.length };
                if !self.select_link(position, backwards) && let Some(window) = self.window() {
                    if backwards { window.selectPreviousKeyView(Some(self)); }
                    else { window.selectNextKeyView(Some(self)); }
                }
                return;
            }
            if matches!(code, 36 | 76 | 49) && self.activate_selected_link() {
                return;
            }
            // SAFETY: Forward unhandled keyboard events to NSTextView.
            unsafe { let _: () = msg_send![super(self), keyDown: event]; }
        }
    }
);

impl RichText {
    fn activate_selected_link(&self) -> bool {
        let selected = self.selectedRange();
        // SAFETY: NSTextView owns the text storage throughout this call.
        let Some(storage) = (unsafe { self.textStorage() }) else {
            return false;
        };
        if selected.length == 0 || selected.location + selected.length > storage.length() {
            return false;
        }
        // SAFETY: AppKit exports the link attribute name and the selection is in range.
        let (link, range) = unsafe { attr_at(&storage, NSLinkAttributeName, selected.location) };
        if range != selected {
            return false;
        }
        let Some(link) = link else { return false };
        // SAFETY: The parent is the pane that owns this text view.
        let Some(pane) =
            (unsafe { self.superview() }).and_then(|v| v.downcast::<RoamRustRichPane>().ok())
        else {
            return false;
        };
        pane.open_link(&link);
        true
    }

    fn storage_len(&self) -> usize {
        // SAFETY: The text storage is owned by the text system.
        unsafe { self.textStorage() }.map_or(0, |s| s.length())
    }

    fn select_link(&self, position: usize, backwards: bool) -> bool {
        // SAFETY: The text storage is owned by the text system.
        let Some(storage) = (unsafe { self.textStorage() }) else {
            return false;
        };
        let mut i = 0;
        let mut found = None;
        while i < storage.length() {
            // SAFETY: AppKit exports the link attribute name.
            let (link, range) = unsafe { attr_at(&storage, NSLinkAttributeName, i) };
            if link.is_some()
                && if backwards {
                    range.location + range.length <= position
                } else {
                    range.location >= position
                }
            {
                found = Some(range);
                if !backwards {
                    break;
                }
            }
            i = (range.location + range.length).max(i + 1);
        }
        if let Some(range) = found {
            self.setSelectedRange(range);
            self.scrollRangeToVisible(range);
            true
        } else {
            false
        }
    }
}

fn symbol(name: &NSString) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(name, None)
}

fn draw_surfaces(state: &State) {
    let len = state.storage.length();
    let mut i = 0;
    while i < len {
        let (code, range) = attr_at(&state.storage, code_key(), i);
        if code.is_some() && range.length > 0 {
            // SAFETY: The character range is within the current text storage.
            let glyphs = unsafe {
                state
                    .manager
                    .glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut())
            };
            if glyphs.length > 0 {
                // SAFETY: The glyph indices are within the laid-out range.
                let (first, last) = unsafe {
                    (
                        state
                            .manager
                            .lineFragmentRectForGlyphAtIndex_effectiveRange(
                                glyphs.location,
                                std::ptr::null_mut(),
                            ),
                        state
                            .manager
                            .lineFragmentRectForGlyphAtIndex_effectiveRange(
                                glyphs.location + glyphs.length - 1,
                                std::ptr::null_mut(),
                            ),
                    )
                };
                let rect = NSRect::new(
                    NSPoint::new(1., first.origin.y + 1.),
                    NSSize::new(
                        (state.width - 2.).max(1.),
                        (last.origin.y + last.size.height - first.origin.y + 6.).max(1.),
                    ),
                );
                NSColor::systemGrayColor()
                    .colorWithAlphaComponent(0.12)
                    .setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, 9., 9.).fill();
            }
        }
        i = (range.location + range.length).max(i + 1);
    }
    for key in [quote_key(), inline_key()] {
        let mut i = 0;
        while i < len {
            let (value, range) = attr_at(&state.storage, key, i);
            if let Some(value) = value.filter(|_| range.length > 0) {
                // SAFETY: The character range is valid in the text storage.
                let glyphs = unsafe {
                    state
                        .manager
                        .glyphRangeForCharacterRange_actualCharacterRange(
                            range,
                            std::ptr::null_mut(),
                        )
                };
                if key == quote_key() && glyphs.length > 0 {
                    let depth = value
                        .downcast::<NSNumber>()
                        .ok()
                        .map_or(0, |n| n.unsignedIntegerValue());
                    // SAFETY: The glyph indices are within the laid-out range.
                    let (first, last) = unsafe {
                        (
                            state
                                .manager
                                .lineFragmentRectForGlyphAtIndex_effectiveRange(
                                    glyphs.location,
                                    std::ptr::null_mut(),
                                ),
                            state
                                .manager
                                .lineFragmentRectForGlyphAtIndex_effectiveRange(
                                    glyphs.location + glyphs.length - 1,
                                    std::ptr::null_mut(),
                                ),
                        )
                    };
                    NSColor::separatorColor().setFill();
                    for d in 0..depth {
                        let s = state.scale;
                        let r = NSRect::new(
                            NSPoint::new((2. + 14. * d as f64) * s, first.origin.y + 2. * s),
                            NSSize::new(
                                2. * s,
                                (last.origin.y + last.size.height - first.origin.y - 4. * s)
                                    .max(1.),
                            ),
                        );
                        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, s, s).fill();
                    }
                } else if key == inline_key() {
                    let mut p = glyphs.location;
                    while p < glyphs.location + glyphs.length {
                        let mut fragment = NSRange::default();
                        // SAFETY: p is a valid glyph index and fragment is writable.
                        unsafe {
                            state
                                .manager
                                .lineFragmentRectForGlyphAtIndex_effectiveRange(p, &mut fragment);
                        }
                        let end = (fragment.location + fragment.length)
                            .min(glyphs.location + glyphs.length);
                        if end <= p {
                            break;
                        }
                        let r = state.manager.boundingRectForGlyphRange_inTextContainer(
                            NSRange::new(p, end - p),
                            &state.container,
                        );
                        let r = NSRect::new(
                            NSPoint::new(r.origin.x - 3., r.origin.y - 1.),
                            NSSize::new(r.size.width + 6., r.size.height + 2.),
                        );
                        NSColor::systemGrayColor()
                            .colorWithAlphaComponent(0.12)
                            .setFill();
                        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 4., 4.).fill();
                        p = end;
                    }
                }
            }
            i = (range.location + range.length).max(i + 1);
        }
    }
}

use objc2_foundation::NSObjectProtocol;

/// Replace selectable content while retaining selections in unchanged text.
pub(super) fn replace_preserving_selection(
    text_view: &NSTextView,
    storage: &NSTextStorage,
    out: &NSAttributedString,
) {
    // TextKit selections use UTF-16 offsets. Preserve ranges in unchanged text.
    let selected = text_view.selectedRanges();
    let old: Vec<u16> = storage.string().to_string().encode_utf16().collect();
    let next: Vec<u16> = out.string().to_string().encode_utf16().collect();
    let common = old.iter().zip(&next).take_while(|(a, b)| a == b).count();
    let suffix = old[common..]
        .iter()
        .rev()
        .zip(next[common..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    storage.beginEditing();
    storage.setAttributedString(out);
    storage.endEditing();
    let mut restored = Vec::new();
    for value in selected.iter() {
        let Some(mut range) = value.get_range() else {
            continue;
        };
        if suffix > 0 && range.location >= old.len() - suffix && range.location <= old.len() {
            range.location = next.len() - (old.len() - range.location);
        } else if range.location > common {
            range.location = common.min(next.len());
            range.length = 0;
        }
        range.location = range.location.min(next.len());
        range.length = range.length.min(next.len() - range.location);
        // SAFETY: The NSValue contains an NSRange for the text view's selection.
        restored.push(unsafe { NSValue::valueWithRange(range) });
    }
    if !restored.is_empty() {
        let ranges = NSArray::from_retained_slice(&restored);
        text_view.setSelectedRanges(&ranges);
    }
}

fn render(pane: &RoamRustRichPane, state: &mut State) {
    state.last_width = -1.;
    let out = plain("");
    state.blocks.clear();
    state.has_tables = false;
    let lines: Vec<&str> = state.source.split('\n').collect();
    let mut i = 0;
    let mut key = 0;
    while i < lines.len() {
        let line = lines[i];
        let trim = line.trim();
        if let Some((marker, count)) = fence(trim) {
            let language = trim[count..].split_whitespace().next().unwrap_or("");
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() {
                let candidate = lines[i].trim();
                if let Some((m, n)) = fence(candidate)
                    && m == marker
                    && n >= count
                    && candidate[n..].trim().is_empty()
                {
                    break;
                }
                code.push(lines[i]);
                i += 1;
            }
            key += 1;
            let code = code.join("\n");
            let code_lines: Vec<&str> = code.split('\n').collect();
            let collapsible = code_lines.len() > 16;
            let expanded = state.expanded.contains(&key);
            let shown = if collapsible && !expanded {
                code_lines[..12].join("\n")
            } else {
                code.clone()
            };
            let scale = state.scale;
            let start = out.length();
            let header_style = paragraph(6. * scale, 0., 12. * scale, 12. * scale, 90. * scale);
            header_style.setMinimumLineHeight(30. * scale);
            let header = styled(
                &format!(
                    "{}\n",
                    if language.is_empty() {
                        "Code"
                    } else {
                        language
                    }
                ),
                &font(12. * scale, MEDIUM),
                &header_style,
            );
            // SAFETY: Colors and numeric markers use the expected attribute value types.
            unsafe {
                add(
                    &header,
                    NSForegroundColorAttributeName,
                    &NSColor::secondaryLabelColor(),
                    NSRange::new(0, header.length()),
                );
                add(
                    &header,
                    code_key(),
                    &NSNumber::numberWithUnsignedInteger(key),
                    NSRange::new(0, header.length()),
                );
            }
            out.appendAttributedString(&header);
            let header_range = NSRange::new(start, header.length());
            let body = highlighted(
                &shown,
                scale,
                matches!(language.to_ascii_lowercase().as_str(), "diff" | "patch"),
            );
            if body.length() > 0 {
                let all = NSRange::new(0, body.length());
                // SAFETY: The paragraph style and code marker are valid attributes.
                unsafe {
                    add(
                        &body,
                        NSParagraphStyleAttributeName,
                        &paragraph(0., 2. * scale, 12. * scale, 12. * scale, 12. * scale),
                        all,
                    );
                    add(
                        &body,
                        code_key(),
                        &NSNumber::numberWithUnsignedInteger(key),
                        all,
                    );
                }
            }
            out.appendAttributedString(&body);
            let end = plain("\n");
            // SAFETY: These values match the font, paragraph and code marker attributes.
            unsafe {
                add(
                    &end,
                    NSFontAttributeName,
                    &mono(12. * scale),
                    NSRange::new(0, 1),
                );
                add(
                    &end,
                    NSParagraphStyleAttributeName,
                    &paragraph(0., 2. * scale, 12. * scale, 12. * scale, 12. * scale),
                    NSRange::new(0, 1),
                );
                add(
                    &end,
                    code_key(),
                    &NSNumber::numberWithUnsignedInteger(key),
                    NSRange::new(0, 1),
                );
            }
            out.appendAttributedString(&end);
            state.blocks.insert(
                key,
                CodeBlock {
                    code,
                    header: header_range,
                    collapsible,
                    expanded,
                },
            );
            append(
                &out,
                "\n",
                &font(7. * scale, REGULAR),
                &paragraph(0., 0., 0., 0., 0.),
            );
        } else if i + 1 < lines.len() && line.contains('|') && table_rule(lines[i + 1]) {
            state.has_tables = true;
            let start = i;
            i += 1;
            while i + 1 < lines.len()
                && lines[i + 1].contains('|')
                && !lines[i + 1].trim().is_empty()
            {
                i += 1;
            }
            table(&out, &lines[start..=i], state.scale, state.width);
        } else {
            prose(&out, line, state.scale);
            if i + 1 == lines.len() && out.length() > 0 && out.string().to_string().ends_with('\n')
            {
                out.deleteCharactersInRange(NSRange::new(out.length() - 1, 1));
            }
        }
        i += 1;
    }

    replace_preserving_selection(&state.text, &state.storage, &out);

    let mut previous = std::mem::take(&mut state.buttons);
    for (&key, block) in &state.blocks {
        for kind in 0..=usize::from(block.collapsible) {
            let tag = key * 2 + kind;
            let button = previous.remove(&tag).unwrap_or_else(|| {
                let button: Retained<NSButton> = AgentButton::new().into_super();
                // SAFETY: The pane implements codeAction: and remains the button's parent.
                unsafe {
                    button.setTarget(Some(pane));
                    button.setAction(Some(sel!(codeAction:)));
                }
                button.setImage(symbol(ns_string!("doc.on.doc")).as_deref());
                button.setBordered(false);
                button.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                button.setImagePosition(NSCellImagePosition::ImageOnly);
                button.setTag(tag as isize);
                pane.addSubview(&button);
                button
            });
            if kind == 1 {
                button.setImage(
                    symbol(if block.expanded {
                        ns_string!("chevron.up")
                    } else {
                        ns_string!("chevron.down")
                    })
                    .as_deref(),
                );
                let label = if block.expanded {
                    ns_string!("Collapse code")
                } else {
                    ns_string!("Expand code")
                };
                button.setToolTip(Some(label));
                // SAFETY: NSButton supports the accessibility label setter.
                unsafe {
                    let _: () = msg_send![&*button, setAccessibilityLabel: label];
                }
            } else if button.toolTip().is_none() {
                button.setToolTip(Some(ns_string!("Copy code")));
                // SAFETY: NSButton supports the accessibility label setter.
                unsafe {
                    let _: () = msg_send![&*button, setAccessibilityLabel: ns_string!("Copy code")];
                }
            }
            state.buttons.insert(tag, button);
        }
    }
    for button in previous.values() {
        button.removeFromSuperview();
    }
    pane.setNeedsLayout(true);
    pane.setNeedsDisplay(true);
}

pub(super) struct RichView {
    pane: Retained<RoamRustRichPane>,
}

impl RichView {
    pub(super) fn new(
        open_url: impl Fn(String) + 'static,
        on_height_change: impl Fn() + 'static,
    ) -> Self {
        // SAFETY: NSView's initializer is called on an allocated subclass with initialized ivars.
        let pane: Retained<RoamRustRichPane> = unsafe {
            let allocated = RoamRustRichPane::alloc(mtm()).set_ivars(RefCell::new(None));
            msg_send![super(allocated), initWithFrame: NSRect::default()]
        };
        let storage = NSTextStorage::new();
        let manager = NSLayoutManager::new();
        let container =
            NSTextContainer::initWithSize(NSTextContainer::alloc(), NSSize::new(1., f64::MAX));
        container.setLineFragmentPadding(0.);
        container.setWidthTracksTextView(false);
        storage.addLayoutManager(&manager);
        manager.addTextContainer(&container);
        manager.setDelegate(Some(ProtocolObject::from_ref(&*pane)));
        // SAFETY: NSTextView's designated initializer accepts the configured text container.
        let text: Retained<RichText> = unsafe {
            let allocated = RichText::alloc(mtm()).set_ivars(());
            msg_send![super(allocated), initWithFrame: NSRect::default(), textContainer: &*container]
        };
        text.setDelegate(Some(ProtocolObject::from_ref(&*pane)));
        text.setEditable(false);
        text.setSelectable(true);
        text.setRichText(true);
        text.setDrawsBackground(false);
        text.setTextContainerInset(NSSize::default());
        text.setVerticallyResizable(false);
        text.setHorizontallyResizable(false);
        text.setAutomaticLinkDetectionEnabled(false);
        let empty = objc2_foundation::NSDictionary::new();
        // SAFETY: An empty dictionary has no invalid attribute values.
        unsafe { text.setLinkTextAttributes(Some(&empty)) };
        pane.addSubview(&text);
        *pane.ivars().borrow_mut() = Some(State {
            storage,
            manager,
            container,
            text,
            source: String::new(),
            scale: 1.,
            width: 1.,
            last_width: -1.,
            height: 1.,
            has_tables: false,
            expanded: BTreeSet::new(),
            blocks: BTreeMap::new(),
            buttons: BTreeMap::new(),
            open_url: Rc::new(open_url),
            height_changed: Rc::new(on_height_change),
        });
        Self { pane }
    }

    pub(super) fn view(&self) -> Retained<NSView> {
        self.pane.clone().into_super()
    }

    pub(super) fn update_text(&mut self, text: &str, scale: f64) {
        let scale = if scale > 0. { scale } else { 1. };
        let mut state = self.pane.ivars().borrow_mut();
        let state = state.as_mut().expect("initialized rich view");
        if state.source == text && (state.scale - scale).abs() < 0.001 {
            return;
        }
        text.clone_into(&mut state.source);
        state.scale = scale;
        render(&self.pane, state);
    }

    pub(super) fn exercise_table() -> bool {
        let mut view = Self::new(|_| {}, || {});
        view.update_text(
            "| **Type | Meaning** |\n| --- | --- |\n| Rust | Slice |",
            1.,
        );
        if view.height_for_width(640.) <= 0. {
            return false;
        }
        let state = view.pane.ivars().borrow();
        let Some(state) = state.as_ref() else {
            return false;
        };
        let text = state.storage.string().to_string();
        text.contains("Meaning") && !text.contains("**") && state.has_tables
    }

    pub(super) fn exercise_updates() -> bool {
        use std::time::Instant;

        let mut view = Self::new(|_| {}, || {});
        let mut body = "**Example**\n```rust\nlet value = 42;\n```\n\n| Type | Meaning |\n| --- | --- |\n| i32 | Signed |\n".to_owned();
        view.update_text(&body, 1.);
        view.height_for_width(420.);
        let Some(copy) = view
            .pane
            .ivars()
            .borrow()
            .as_ref()
            .and_then(|state| state.buttons.get(&2).cloned())
        else {
            return false;
        };
        for phase in 0..2 {
            let mut times = Vec::new();
            for i in 0..32 {
                let start = Instant::now();
                if phase == 0 {
                    body.push_str("More text. ");
                    view.update_text(&body, 1.);
                }
                let height = view.height_for_width(if phase == 0 {
                    420.
                } else {
                    (425 + i * 12) as f64
                });
                times.push(start.elapsed().as_secs_f64() * 1000.);
                // SAFETY: The button's parent is the live pane owned by the view.
                let parent = unsafe { copy.superview() };
                let pane: &NSView = &view.pane;
                if !parent.as_ref().is_some_and(|p| std::ptr::eq(&**p, pane))
                    || copy.isHidden()
                    || height <= 0.
                {
                    return false;
                }
            }
            times.sort_by(f64::total_cmp);
            eprintln!(
                "M11 native rich text {} median {:.3} ms p95 {:.3} ms",
                if phase == 0 { "append" } else { "resize" },
                times[16],
                times[30]
            );
        }
        view.update_text("Plain text", 1.);
        // SAFETY: The retained copy button remains alive after it is removed.
        unsafe { copy.superview() }.is_none()
    }

    pub(super) fn height_for_width(&mut self, width: f64) -> f64 {
        let width = width.floor().max(1.);
        let mut state = self.pane.ivars().borrow_mut();
        let state = state.as_mut().expect("initialized rich view");
        if state.last_width == width {
            return state.height;
        }
        if state.width != width {
            state.width = width;
            if state.has_tables {
                render(&self.pane, state);
            }
        }
        state.last_width = width;
        state
            .container
            .setContainerSize(NSSize::new(width, f64::MAX));
        state.text.setFrame(NSRect::new(
            NSPoint::default(),
            NSSize::new(width, state.height.max(1.)),
        ));
        state.manager.ensureLayoutForTextContainer(&state.container);
        let used = state.manager.usedRectForTextContainer(&state.container);
        state.height = (used.origin.y + used.size.height).ceil().max(1.);
        state.text.setFrame(NSRect::new(
            NSPoint::default(),
            NSSize::new(width, state.height),
        ));
        for (&tag, button) in &state.buttons {
            let Some(block) = state.blocks.get(&(tag / 2)) else {
                button.setHidden(true);
                continue;
            };
            if block.header.length == 0
                || block.header.location >= state.storage.length()
                || width < 70.
            {
                button.setHidden(true);
                continue;
            }
            // SAFETY: The header's first character is within the text storage.
            let glyphs = unsafe {
                state
                    .manager
                    .glyphRangeForCharacterRange_actualCharacterRange(
                        NSRange::new(block.header.location, 1),
                        std::ptr::null_mut(),
                    )
            };
            if glyphs.length == 0 {
                button.setHidden(true);
                continue;
            }
            // SAFETY: The glyph range was returned by the layout manager.
            let rect = unsafe {
                state
                    .manager
                    .lineFragmentRectForGlyphAtIndex_effectiveRange(
                        glyphs.location,
                        std::ptr::null_mut(),
                    )
            };
            let hit_width = 32f64.max(34. * state.scale);
            let hit_height = 28f64.max(30. * state.scale);
            let offset = if tag % 2 == 1 { hit_width + 4. } else { 2. };
            button.setHidden(
                width
                    < if tag % 2 == 1 {
                        2. * hit_width + 38. * state.scale
                    } else {
                        hit_width + 32. * state.scale
                    },
            );
            button.setFrame(NSRect::new(
                NSPoint::new(
                    (width - hit_width - offset).max(0.),
                    rect.origin.y + rect.size.height / 2. - hit_height / 2. + 3. * state.scale,
                ),
                NSSize::new(hit_width, hit_height),
            ));
        }
        state.height
    }
}
