//! Local Reader view. Copy a bounded, sanitized subset of the live document
//! into a shadow tree. The original document stays in place for restoration.

use super::{CefString, Engine};
use cef::{ImplBrowser, ImplFrame};

const TOGGLE: &str = r#"
(() => {
    const id = 'roam-local-reader-view';
    const existing = document.getElementById(id);
    if (existing && existing.__roamReaderClose) {
        existing.__roamReaderClose();
        return;
    }
    if (existing || !document.documentElement || !document.body) return;

    // Score prose-bearing ancestors. Limit both the scan and the output so
    // unusually large pages cannot monopolize the renderer.
    const scores = new Map();
    const paragraphs = document.querySelectorAll('p, pre, blockquote');
    for (let i = 0; i < Math.min(paragraphs.length, 2500); i++) {
        const p = paragraphs[i];
        if (p.closest('nav, footer, header, aside, form, [hidden], [aria-hidden="true"]')) continue;
        const text = (p.textContent || '').trim();
        if (text.length < 45) continue;
        const points = 1 + Math.min(5, Math.floor(text.length / 100))
            + Math.min(4, (text.match(/[.!?。؟]/g) || []).length);
        let ancestor = p.parentElement;
        for (let depth = 0; ancestor && depth < 5; depth++, ancestor = ancestor.parentElement) {
            scores.set(ancestor, (scores.get(ancestor) || 0) + points / (depth + 1));
            if (ancestor === document.body) break;
        }
    }
    for (const [node, score] of scores) {
        const semantic = node.matches('article, main, [role="main"]');
        scores.set(node, score + (semantic ? 12 : 0));
    }
    const candidates = [...scores.entries()].sort((a, b) => b[1] - a[1]).slice(0, 12);
    let source = null;
    let best = 0;
    for (const [node, score] of candidates) {
        const length = (node.textContent || '').trim().length;
        if (length < 160) continue;
        let linked = 0;
        for (const a of node.querySelectorAll('a')) linked += (a.textContent || '').length;
        const adjusted = score * (1 - Math.min(0.95, linked / length));
        if (adjusted > best) { source = node; best = adjusted; }
    }

    const host = document.createElement('div');
    host.id = id;
    const shadow = host.attachShadow({mode: 'open'});
    const css = `
        :host {
            all: initial !important;
            display: block !important;
            position: fixed !important;
            inset: 0 !important;
            z-index: 2147483647 !important;
            overflow: auto !important;
            overscroll-behavior: contain !important;
            background: #f7f5ef !important;
            color: #242424 !important;
            color-scheme: light dark !important;
        }
        * { box-sizing: border-box; }
        .bar { position: sticky; top: 0; z-index: 1; padding: 12px 20px;
            background: #f7f5ef; border-bottom: 1px solid #d5d1c9;
            font: 14px system-ui, sans-serif; text-align: center; }
        button { font: inherit; color: inherit; cursor: pointer; border: 1px solid #aaa;
            border-radius: 8px; padding: 6px 12px; background: transparent; }
        article { max-width: 720px; margin: 0 auto; padding: 36px 24px 80px;
            font: 19px/1.65 Georgia, 'Times New Roman', serif; overflow-wrap: anywhere;
            text-align: start; }
        h1, h2, h3, h4, h5, h6 { line-height: 1.25; margin: 1.25em 0 .55em; }
        h1 { font-size: 2em; } p { margin: 0 0 1em; }
        a { color: #1756a9; text-decoration: underline; }
        blockquote { margin: 1em 0; padding-inline-start: 1em; border-inline-start: 3px solid #aaa; }
        pre { white-space: pre-wrap; overflow-wrap: anywhere; }
        code, pre { font-family: ui-monospace, monospace; font-size: .9em; }
        table { border-collapse: collapse; } td, th { padding: .3em .6em; border: 1px solid #aaa; }
        @media (prefers-color-scheme: dark) {
            :host { background: #242424 !important; color: #e8e5df !important; }
            .bar { background: #242424; border-color: #555; }
            a { color: #9dc6ff; }
        }
        @media (max-width: 480px) { article { font-size: 17px; padding: 20px 16px 48px; } }
    `;
    try {
        const sheet = new CSSStyleSheet();
        sheet.replaceSync(css);
        shadow.adoptedStyleSheets = [sheet];
    } catch {
        const style = document.createElement('style');
        style.textContent = css;
        shadow.appendChild(style);
    }
    const bar = document.createElement('div');
    bar.className = 'bar';
    const close = document.createElement('button');
    close.type = 'button';
    close.textContent = 'Exit Reader';
    bar.appendChild(close);
    shadow.appendChild(bar);
    const article = document.createElement('article');
    shadow.appendChild(article);

    // Rebuild nodes from a fixed allowlist. Source HTML, styles, scripts,
    // images and forms are never inserted into the view.
    const allowed = new Set(['p','h1','h2','h3','h4','h5','h6','ul','ol','li',
        'blockquote','pre','code','em','strong','b','i','s','sub','sup','br','hr',
        'table','thead','tbody','tr','th','td','a']);
    const skip = new Set(['script','style','noscript','template','svg','math','iframe',
        'object','embed','form','input','button','select','textarea','nav','footer','aside']);
    let nodes = 0, chars = 0;
    function copy(node, parent, depth) {
        if (++nodes > 12000 || chars >= 250000 || depth > 80) return;
        if (node.nodeType === Node.TEXT_NODE) {
            const text = (node.textContent || '').slice(0, 250000 - chars);
            chars += text.length;
            parent.appendChild(document.createTextNode(text));
            return;
        }
        if (node.nodeType !== Node.ELEMENT_NODE) return;
        const tag = node.localName.toLowerCase();
        if (skip.has(tag) || node.hidden || node.getAttribute('aria-hidden') === 'true') return;
        const style = getComputedStyle(node);
        if (style.display === 'none' || style.visibility === 'hidden') return;
        let target = parent;
        if (allowed.has(tag)) {
            if (tag === 'a') {
                try {
                    const href = node.getAttribute('href');
                    if (!href || !href.trim()) throw new Error('Empty link');
                    const url = new URL(href, document.baseURI);
                    if (url.protocol === 'https:' || url.protocol === 'http:') {
                        target = document.createElement('a');
                        target.href = url.href;
                        target.rel = 'noreferrer noopener';
                    }
                } catch {}
            } else {
                target = document.createElement(tag);
            }
            if (target !== parent) parent.appendChild(target);
        }
        for (const child of node.childNodes) {
            if (nodes >= 12000 || chars >= 250000) break;
            copy(child, target, depth + 1);
        }
    }
    if (source) {
        copy(source, article, 0);
        if (!article.textContent.trim()) source = null;
    }
    if (source) {
        const section = source.closest('article, main, [role="main"]');
        if (!article.querySelector('h1')) {
            const heading = section && section.querySelector('h1');
            const title = ((heading && heading.textContent) || document.title || '').trim().slice(0, 300);
            if (title) {
                const h1 = document.createElement('h1');
                h1.textContent = title;
                article.prepend(h1);
            }
        }
        const direction = source.closest('[dir]') || document.documentElement;
        if (direction.dir === 'rtl' || direction.dir === 'ltr') article.dir = direction.dir;
        if (document.documentElement.lang) article.lang = document.documentElement.lang;
    }
    if (!source) {
        const message = document.createElement('p');
        message.textContent = 'No readable article was found on this page.';
        article.replaceChildren(message);
    }
    const previousFocus = document.activeElement;
    const onKey = event => {
        if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            finish();
        }
    };
    function finish() {
        document.removeEventListener('keydown', onKey, true);
        host.remove();
        if (previousFocus && previousFocus.isConnected && typeof previousFocus.focus === 'function')
            previousFocus.focus({preventScroll: true});
    }
    host.__roamReaderClose = finish;
    close.addEventListener('click', finish);
    document.addEventListener('keydown', onKey, true);
    document.documentElement.appendChild(host);
    close.focus({preventScroll: true});
})();
"#;

impl Engine {
    /// Toggle Reader on the current main document. Navigation naturally
    /// discards the overlay and its listeners with the old document.
    pub fn reader(&self, id: usize) {
        let Some(frame) = self.page(id).and_then(|page| page.browser.main_frame()) else {
            return;
        };
        frame.execute_java_script(Some(&CefString::from(TOGGLE)), None, 0);
    }
}
