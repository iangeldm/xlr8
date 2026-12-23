//! Elements, attributes, events and values of HTML, Astro and JSX, to
//! complete them without a language server (SPEC 40).
//!
//! Names are the HTML ones; JSX renames them at the end. A `!` marks an
//! attribute without a value, and a `{` one whose value goes in braces.

use super::complete::WordCandidate;
use super::markup::{Dialect, MarkupContext};

/// Every element, with the attributes only it has.
const ELEMENTS: &[(&str, &str)] = &[
    ("div", ""),
    ("span", ""),
    ("p", ""),
    (
        "a",
        "href target rel download hreflang ping referrerpolicy type",
    ),
    (
        "img",
        "src alt width height loading decoding srcset sizes fetchpriority crossorigin referrerpolicy usemap ismap!",
    ),
    (
        "button",
        "type disabled! name value form formaction formmethod formnovalidate! formtarget popovertarget popovertargetaction",
    ),
    (
        "input",
        "type name value placeholder required! disabled! checked! readonly! min max step minlength maxlength pattern multiple! accept autocomplete list size src alt width height form capture dirname formaction formmethod formnovalidate! formtarget popovertarget popovertargetaction",
    ),
    ("h1", ""),
    ("h2", ""),
    ("h3", ""),
    ("h4", ""),
    ("h5", ""),
    ("h6", ""),
    ("ul", ""),
    ("ol", "start reversed! type"),
    ("li", "value"),
    ("section", ""),
    ("article", ""),
    ("header", ""),
    ("footer", ""),
    ("main", ""),
    ("nav", ""),
    ("aside", ""),
    ("label", "for"),
    (
        "form",
        "action method enctype target autocomplete novalidate! name rel accept-charset",
    ),
    (
        "textarea",
        "name placeholder rows cols required! disabled! readonly! minlength maxlength wrap autocomplete form dirname",
    ),
    (
        "select",
        "name multiple! required! disabled! size autocomplete form",
    ),
    ("option", "value selected! disabled! label"),
    ("optgroup", "label disabled!"),
    ("fieldset", "disabled! form name"),
    ("legend", ""),
    ("datalist", ""),
    ("output", "for form name"),
    ("progress", "value max"),
    ("meter", "value min max low high optimum"),
    ("table", ""),
    ("thead", ""),
    ("tbody", ""),
    ("tfoot", ""),
    ("tr", ""),
    ("th", "colspan rowspan scope headers abbr"),
    ("td", "colspan rowspan headers"),
    ("caption", ""),
    ("colgroup", "span"),
    ("col", "span"),
    (
        "video",
        "src controls! autoplay! loop! muted! playsinline! poster preload width height crossorigin controlslist disablepictureinpicture! disableremoteplayback!",
    ),
    (
        "audio",
        "src controls! autoplay! loop! muted! preload crossorigin controlslist disableremoteplayback!",
    ),
    ("source", "src type srcset sizes media width height"),
    ("track", "src kind srclang label default!"),
    ("picture", ""),
    ("figure", ""),
    ("figcaption", ""),
    ("canvas", "width height"),
    (
        "iframe",
        "src srcdoc title width height loading allow allowfullscreen! sandbox referrerpolicy name",
    ),
    ("embed", "src type width height"),
    ("object", "data type name width height form"),
    ("map", "name"),
    (
        "area",
        "href alt coords shape target rel download ping referrerpolicy",
    ),
    ("strong", ""),
    ("em", ""),
    ("b", ""),
    ("i", ""),
    ("u", ""),
    ("s", ""),
    ("small", ""),
    ("mark", ""),
    ("code", ""),
    ("pre", ""),
    ("kbd", ""),
    ("samp", ""),
    ("var", ""),
    ("sub", ""),
    ("sup", ""),
    ("abbr", ""),
    ("cite", ""),
    ("q", "cite"),
    ("blockquote", "cite"),
    ("dfn", ""),
    ("time", "datetime"),
    ("data", "value"),
    ("address", ""),
    ("del", "cite datetime"),
    ("ins", "cite datetime"),
    ("bdi", ""),
    ("bdo", ""),
    ("ruby", ""),
    ("rt", ""),
    ("rp", ""),
    ("wbr", ""),
    ("br", ""),
    ("hr", ""),
    ("dl", ""),
    ("dt", ""),
    ("dd", ""),
    ("details", "open! name"),
    ("summary", ""),
    ("dialog", "open!"),
    ("menu", ""),
    ("search", ""),
    ("hgroup", ""),
    (
        "template",
        "shadowrootmode shadowrootclonable! shadowrootdelegatesfocus!",
    ),
    ("slot", "name"),
    ("html", "xmlns"),
    ("head", ""),
    ("body", ""),
    ("title", ""),
    ("meta", "name content charset http-equiv property media"),
    (
        "link",
        "rel href as type media sizes crossorigin integrity hreflang referrerpolicy fetchpriority disabled! imagesrcset imagesizes blocking",
    ),
    ("base", "href target"),
    (
        "script",
        "src type async! defer! crossorigin integrity nomodule! referrerpolicy fetchpriority blocking",
    ),
    ("style", "media blocking"),
    ("noscript", ""),
    (
        "svg",
        "viewBox xmlns width height fill stroke stroke-width stroke-linecap stroke-linejoin preserveAspectRatio",
    ),
    (
        "path",
        "d fill stroke stroke-width stroke-linecap stroke-linejoin fill-rule clip-rule transform opacity",
    ),
    ("g", "fill stroke stroke-width transform opacity clip-path"),
    (
        "circle",
        "cx cy r fill stroke stroke-width transform opacity",
    ),
    (
        "rect",
        "x y width height rx ry fill stroke stroke-width transform opacity",
    ),
    ("line", "x1 y1 x2 y2 stroke stroke-width stroke-linecap"),
    ("polyline", "points fill stroke stroke-width"),
    ("polygon", "points fill stroke stroke-width"),
    ("ellipse", "cx cy rx ry fill stroke stroke-width"),
    ("defs", ""),
    ("use", "href x y width height"),
    ("symbol", "viewBox preserveAspectRatio"),
    (
        "linearGradient",
        "x1 y1 x2 y2 gradientUnits gradientTransform",
    ),
    (
        "radialGradient",
        "cx cy r fx fy gradientUnits gradientTransform",
    ),
    ("stop", "offset stop-color stop-opacity"),
    ("clipPath", "clipPathUnits"),
];

/// Attributes of every element.
const GLOBAL: &str = "class id style title hidden! lang dir tabindex role slot part draggable \
contenteditable spellcheck translate accesskey autocapitalize autofocus! enterkeyhint inert! \
inputmode is itemid itemprop itemref itemscope! itemtype nonce popover \
aria-label aria-labelledby aria-describedby aria-hidden aria-expanded aria-controls aria-current \
aria-live aria-atomic aria-busy aria-checked aria-disabled aria-errormessage aria-haspopup \
aria-invalid aria-level aria-modal aria-multiline aria-multiselectable aria-orientation aria-owns \
aria-placeholder aria-posinset aria-pressed aria-readonly aria-relevant aria-required \
aria-roledescription aria-rowcount aria-rowindex aria-rowspan aria-colcount aria-colindex \
aria-colspan aria-selected aria-setsize aria-sort aria-valuemax aria-valuemin aria-valuenow \
aria-valuetext aria-activedescendant aria-autocomplete aria-details aria-flowto aria-keyshortcuts \
data-";

/// Directives of Astro's own.
const ASTRO: &str = "class:list{ set:html{ set:text{ is:inline! is:global! is:raw! define:vars{ \
client:load! client:idle! client:visible! client:media client:only server:defer! \
transition:name transition:animate transition:persist! transition:persist-props";

/// What JSX adds to every element.
const JSX: &str = "key{ ref{ dangerouslySetInnerHTML{ suppressHydrationWarning!";

/// What React adds to the elements of a form.
const JSX_FORM: &str = "defaultValue defaultChecked!";

/// Names JSX spells another way; the rest of the `-` and `:` ones stay.
const JSX_NAMES: &[(&str, &str)] = &[
    ("class", "className"),
    ("for", "htmlFor"),
    ("tabindex", "tabIndex"),
    ("readonly", "readOnly"),
    ("maxlength", "maxLength"),
    ("minlength", "minLength"),
    ("colspan", "colSpan"),
    ("rowspan", "rowSpan"),
    ("autocomplete", "autoComplete"),
    ("autofocus", "autoFocus"),
    ("autoplay", "autoPlay"),
    ("autocapitalize", "autoCapitalize"),
    ("contenteditable", "contentEditable"),
    ("spellcheck", "spellCheck"),
    ("accesskey", "accessKey"),
    ("enterkeyhint", "enterKeyHint"),
    ("inputmode", "inputMode"),
    ("itemid", "itemID"),
    ("itemprop", "itemProp"),
    ("itemref", "itemRef"),
    ("itemscope", "itemScope"),
    ("itemtype", "itemType"),
    ("crossorigin", "crossOrigin"),
    ("srcset", "srcSet"),
    ("srcdoc", "srcDoc"),
    ("srclang", "srcLang"),
    ("hreflang", "hrefLang"),
    ("referrerpolicy", "referrerPolicy"),
    ("fetchpriority", "fetchPriority"),
    ("usemap", "useMap"),
    ("novalidate", "noValidate"),
    ("nomodule", "noModule"),
    ("enctype", "encType"),
    ("accept-charset", "acceptCharset"),
    ("http-equiv", "httpEquiv"),
    ("charset", "charSet"),
    ("datetime", "dateTime"),
    ("playsinline", "playsInline"),
    ("controlslist", "controlsList"),
    ("disablepictureinpicture", "disablePictureInPicture"),
    ("disableremoteplayback", "disableRemotePlayback"),
    ("allowfullscreen", "allowFullScreen"),
    ("formaction", "formAction"),
    ("formmethod", "formMethod"),
    ("formnovalidate", "formNoValidate"),
    ("formtarget", "formTarget"),
    ("popovertarget", "popoverTarget"),
    ("popovertargetaction", "popoverTargetAction"),
    ("imagesrcset", "imageSrcSet"),
    ("imagesizes", "imageSizes"),
    ("stroke-width", "strokeWidth"),
    ("stroke-linecap", "strokeLinecap"),
    ("stroke-linejoin", "strokeLinejoin"),
    ("fill-rule", "fillRule"),
    ("clip-rule", "clipRule"),
    ("clip-path", "clipPath"),
    ("stop-color", "stopColor"),
    ("stop-opacity", "stopOpacity"),
];

/// Events by the type of their handler in React. HTML writes them in small
/// letters.
const EVENTS: &[(&str, &str)] = &[
    (
        "MouseEventHandler",
        "onClick onDoubleClick onMouseDown onMouseUp onMouseEnter onMouseLeave onMouseMove onMouseOver onMouseOut onContextMenu onAuxClick",
    ),
    ("ChangeEventHandler", "onChange"),
    (
        "FormEventHandler",
        "onSubmit onInput onReset onInvalid onBeforeInput",
    ),
    ("KeyboardEventHandler", "onKeyDown onKeyUp onKeyPress"),
    ("FocusEventHandler", "onFocus onBlur"),
    (
        "PointerEventHandler",
        "onPointerDown onPointerUp onPointerMove onPointerEnter onPointerLeave onPointerOver onPointerOut onPointerCancel onGotPointerCapture onLostPointerCapture",
    ),
    (
        "TouchEventHandler",
        "onTouchStart onTouchEnd onTouchMove onTouchCancel",
    ),
    (
        "DragEventHandler",
        "onDrag onDragStart onDragEnd onDragEnter onDragLeave onDragOver onDrop",
    ),
    ("WheelEventHandler", "onWheel"),
    ("UIEventHandler", "onScroll onScrollEnd"),
    ("ClipboardEventHandler", "onCopy onCut onPaste"),
    (
        "CompositionEventHandler",
        "onCompositionStart onCompositionEnd onCompositionUpdate",
    ),
    (
        "AnimationEventHandler",
        "onAnimationStart onAnimationEnd onAnimationIteration",
    ),
    (
        "TransitionEventHandler",
        "onTransitionStart onTransitionEnd onTransitionCancel onTransitionRun",
    ),
    ("ToggleEventHandler", "onToggle onBeforeToggle"),
    (
        "ReactEventHandler",
        "onLoad onError onSelect onPlay onPause onPlaying onEnded onCanPlay onCanPlayThrough onLoadedData onLoadedMetadata onLoadStart onProgress onDurationChange onRateChange onSeeked onSeeking onStalled onSuspend onTimeUpdate onVolumeChange onWaiting onAbort onEmptied onClose onCancel",
    ),
];

/// Values of an attribute, of one element or (`*`) of any.
const VALUES: &[(&str, &str, &str)] = &[
    (
        "input",
        "type",
        "text email password number checkbox radio button submit reset search tel url date time datetime-local month week color file hidden image range",
    ),
    ("button", "type", "button submit reset"),
    ("ol", "type", "1 a A i I"),
    (
        "script",
        "type",
        "module importmap application/json application/ld+json text/javascript speculationrules",
    ),
    ("*", "target", "_blank _self _parent _top"),
    ("*", "formtarget", "_blank _self _parent _top"),
    (
        "link",
        "rel",
        "stylesheet icon preload modulepreload preconnect dns-prefetch prefetch canonical alternate manifest apple-touch-icon author license next prev search",
    ),
    (
        "*",
        "rel",
        "noopener noreferrer nofollow external author license next prev help tag bookmark me ugc sponsored",
    ),
    (
        "link",
        "as",
        "style script font image fetch document audio video track worker",
    ),
    ("*", "loading", "lazy eager"),
    ("*", "decoding", "async sync auto"),
    ("*", "fetchpriority", "high low auto"),
    ("*", "method", "get post dialog"),
    ("*", "formmethod", "get post dialog"),
    (
        "*",
        "enctype",
        "application/x-www-form-urlencoded multipart/form-data text/plain",
    ),
    (
        "*",
        "autocomplete",
        "on off name given-name family-name additional-name nickname username email current-password new-password one-time-code tel tel-national organization organization-title street-address address-line1 address-line2 address-level1 address-level2 postal-code country country-name cc-name cc-number cc-exp cc-exp-month cc-exp-year cc-csc cc-type bday bday-day bday-month bday-year language sex url photo",
    ),
    (
        "*",
        "role",
        "alert alertdialog application article banner button cell checkbox columnheader combobox complementary contentinfo definition dialog directory document feed figure form grid gridcell group heading img link list listbox listitem log main marquee math menu menubar menuitem menuitemcheckbox menuitemradio navigation none note option presentation progressbar radio radiogroup region row rowgroup rowheader scrollbar search searchbox separator slider spinbutton status switch tab table tablist tabpanel term textbox timer toolbar tooltip tree treegrid treeitem",
    ),
    ("*", "dir", "ltr rtl auto"),
    ("*", "draggable", "true false"),
    ("*", "contenteditable", "true false plaintext-only"),
    ("*", "spellcheck", "true false"),
    ("*", "translate", "yes no"),
    ("*", "popover", "auto manual hint"),
    ("*", "popovertargetaction", "toggle show hide"),
    (
        "*",
        "inputmode",
        "text numeric decimal tel email url search none",
    ),
    (
        "*",
        "enterkeyhint",
        "enter done go next previous search send",
    ),
    (
        "*",
        "autocapitalize",
        "none sentences words characters off on",
    ),
    ("*", "crossorigin", "anonymous use-credentials"),
    ("*", "preload", "none metadata auto"),
    (
        "*",
        "referrerpolicy",
        "no-referrer no-referrer-when-downgrade origin origin-when-cross-origin same-origin strict-origin strict-origin-when-cross-origin unsafe-url",
    ),
    ("*", "scope", "col row colgroup rowgroup"),
    ("*", "wrap", "soft hard"),
    (
        "*",
        "kind",
        "subtitles captions descriptions chapters metadata",
    ),
    ("*", "shape", "rect circle poly default"),
    ("*", "shadowrootmode", "open closed"),
    (
        "iframe",
        "sandbox",
        "allow-scripts allow-same-origin allow-forms allow-popups allow-modals allow-downloads allow-top-navigation allow-presentation allow-pointer-lock allow-orientation-lock",
    ),
    ("meta", "charset", "utf-8"),
    (
        "meta",
        "name",
        "viewport description author keywords robots theme-color color-scheme generator referrer application-name twitter:card twitter:title twitter:description twitter:image",
    ),
    ("*", "stroke-linecap", "butt round square"),
    ("*", "stroke-linejoin", "miter round bevel"),
    ("*", "fill-rule", "nonzero evenodd"),
    ("*", "clip-rule", "nonzero evenodd"),
    ("*", "aria-hidden", "true false"),
    ("*", "aria-atomic", "true false"),
    ("*", "aria-busy", "true false"),
    ("*", "aria-disabled", "true false"),
    ("*", "aria-modal", "true false"),
    ("*", "aria-multiline", "true false"),
    ("*", "aria-multiselectable", "true false"),
    ("*", "aria-readonly", "true false"),
    ("*", "aria-required", "true false"),
    ("*", "aria-expanded", "true false"),
    ("*", "aria-selected", "true false"),
    ("*", "aria-checked", "true false mixed"),
    ("*", "aria-pressed", "true false mixed"),
    (
        "*",
        "aria-current",
        "page step location date time true false",
    ),
    ("*", "aria-live", "polite assertive off"),
    (
        "*",
        "aria-haspopup",
        "true false menu listbox tree grid dialog",
    ),
    ("*", "aria-invalid", "true false grammar spelling"),
    ("*", "aria-orientation", "horizontal vertical undefined"),
    ("*", "aria-relevant", "additions removals text all"),
    ("*", "aria-sort", "ascending descending none other"),
    ("*", "aria-autocomplete", "inline list both none"),
    ("*", "client:only", "react preact svelte vue solid-js lit"),
    ("*", "transition:animate", "fade slide initial none"),
];

/// Elements whose value React can leave to the browser.
const FORM: [&str; 3] = ["input", "textarea", "select"];

/// What the table offers for `prefix` in `context`; nothing in code, nor the
/// props of a component, which only the server knows. `has_value` tells that
/// the attribute already has its `=`.
pub fn candidates(
    dialect: Dialect,
    context: MarkupContext,
    prefix: &str,
    has_value: bool,
) -> Vec<WordCandidate> {
    let mut rows = match context {
        MarkupContext::Code | MarkupContext::TagName { closing: true } => return Vec::new(),
        MarkupContext::Text => names(prefix)
            .map(|name| {
                let body = match (Dialect::is_void(name), dialect) {
                    (true, Dialect::Jsx) => format!("<{name} />"),
                    (true, _) => format!("<{name}>"),
                    (false, _) => format!("<{name}>$0</{name}>"),
                };
                row(name, "Tag", Some(body))
            })
            .collect(),
        MarkupContext::TagName { closing: false } => {
            names(prefix).map(|name| row(name, "Tag", None)).collect()
        }
        MarkupContext::AttrName { tag } if is_component(tag) => return Vec::new(),
        MarkupContext::AttrName { tag } => attributes(dialect, tag, prefix, has_value),
        // In the order of the table: the usual ones first.
        MarkupContext::AttrValue { tag, attr } => {
            return values(tag, attr)
                .filter(|v| starts_with(v, prefix))
                .map(|v| row(v, "Value", None))
                .collect();
        }
    };
    rows.sort_by(|a, b| {
        let key = |r: &WordCandidate| (r.word != prefix, r.word.len());
        key(a).cmp(&key(b)).then_with(|| a.word.cmp(&b.word))
    });
    rows
}

fn names(prefix: &str) -> impl Iterator<Item = &'static str> {
    ELEMENTS
        .iter()
        .map(|(name, _)| *name)
        .filter(move |name| starts_with(name, prefix))
}

fn attributes(dialect: Dialect, tag: &str, prefix: &str, has_value: bool) -> Vec<WordCandidate> {
    let jsx = dialect == Dialect::Jsx;
    let own = ELEMENTS
        .iter()
        .find(|(name, _)| *name == tag)
        .map_or("", |(_, attrs)| attrs);
    let of_dialect = match dialect {
        Dialect::Html => "",
        Dialect::Astro => ASTRO,
        Dialect::Jsx => JSX,
    };
    let form = if jsx && FORM.contains(&tag) {
        JSX_FORM
    } else {
        ""
    };
    let mut rows: Vec<WordCandidate> = [own, form, of_dialect, GLOBAL]
        .iter()
        .flat_map(|list| list.split_whitespace())
        .filter_map(|entry| {
            let name = entry.trim_end_matches(['!', '{']);
            let shown = if jsx { jsx_name(name) } else { name };
            if !starts_with(shown, prefix) {
                return None;
            }
            let body = match entry.as_bytes()[entry.len() - 1] {
                _ if has_value => None,
                b'!' | b'-' => None,
                b'{' => Some(format!("{shown}={{$0}}")),
                _ if jsx && matches!(name, "style" | "tabindex") => Some(format!("{shown}={{$0}}")),
                _ => Some(format!("{shown}=\"$0\"")),
            };
            Some(row(shown, "Attr", body))
        })
        .collect();
    for (handler, events) in EVENTS {
        for event in events.split_whitespace() {
            let name = if jsx {
                event.to_owned()
            } else if event == "onDoubleClick" {
                "ondblclick".to_owned()
            } else {
                event.to_ascii_lowercase()
            };
            if !starts_with(&name, prefix) {
                continue;
            }
            let value = if jsx { "{$0}" } else { "\"$0\"" };
            let body = (!has_value).then(|| format!("{name}={value}"));
            let mut row = row(&name, "Event", body);
            row.detail = jsx.then(|| (*handler).to_owned());
            rows.push(row);
        }
    }
    rows
}

fn values(tag: &str, attr: &str) -> impl Iterator<Item = &'static str> {
    let attr = html_name(attr);
    VALUES
        .iter()
        .find(|(of, name, _)| *name == attr && (*of == tag || *of == "*"))
        .map_or("", |(_, _, values)| values)
        .split_whitespace()
}

fn jsx_name(name: &'static str) -> &'static str {
    JSX_NAMES
        .iter()
        .find(|(html, _)| *html == name)
        .map_or(name, |(_, jsx)| jsx)
}

fn html_name(name: &str) -> &str {
    JSX_NAMES
        .iter()
        .find(|(_, jsx)| *jsx == name)
        .map_or(name, |(html, _)| html)
}

fn is_component(tag: &str) -> bool {
    tag.contains('.') || tag.starts_with(|c: char| c.is_uppercase())
}

fn starts_with(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

fn row(name: &str, badge: &'static str, snippet: Option<String>) -> WordCandidate {
    let mut row = WordCandidate::word_item(name.to_owned(), 0, 1);
    row.badge = badge;
    row.is_snippet = snippet.is_some();
    row.insert_text = snippet;
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(dialect: Dialect, context: MarkupContext, prefix: &str) -> Vec<String> {
        candidates(dialect, context, prefix, false)
            .into_iter()
            .map(|c| c.word)
            .collect()
    }

    const DIV: MarkupContext = MarkupContext::AttrName { tag: "div" };

    #[test]
    fn each_dialect_spells_its_attributes_and_events() {
        use Dialect::{Astro, Html, Jsx};
        assert_eq!(words(Html, DIV, "cla"), ["class"]);
        assert_eq!(words(Astro, DIV, "cla"), ["class", "class:list"]);
        assert_eq!(words(Jsx, DIV, "cla"), ["className"]);
        for dialect in [Html, Astro] {
            assert_eq!(words(dialect, DIV, "oncl"), ["onclick", "onclose"]);
            assert_eq!(words(dialect, DIV, "ondbl"), ["ondblclick"]);
        }
        assert_eq!(words(Jsx, DIV, "oncl"), ["onClick", "onClose"]);
        assert_eq!(words(Jsx, DIV, "tabi"), ["tabIndex"]);
        let label = MarkupContext::AttrName { tag: "label" };
        assert_eq!(words(Jsx, label, "htmlF"), ["htmlFor"]);
        assert_eq!(words(Html, label, "fo"), ["for"]);
        assert!(words(Html, DIV, "fo").is_empty());
        for dialect in [Html, Astro, Jsx] {
            assert_eq!(
                words(dialect, DIV, "aria-lab"),
                ["aria-label", "aria-labelledby"]
            );
            assert_eq!(words(dialect, DIV, "dat"), ["data-"]);
            assert_eq!(words(dialect, DIV, "rol"), ["role"]);
        }
    }

    #[test]
    fn accepting_an_attribute_leaves_the_cursor_in_its_value() {
        let body = |dialect, tag, name: &str, has_value| {
            let rows = candidates(dialect, MarkupContext::AttrName { tag }, name, has_value);
            let row = rows.into_iter().find(|r| r.word == name).expect("a row");
            (row.insert_text, row.detail)
        };
        let some = |s: &str| Some(s.to_owned());
        use Dialect::{Astro, Html, Jsx};
        assert_eq!(body(Html, "a", "href", false), (some("href=\"$0\""), None));
        assert_eq!(body(Html, "a", "href", true), (None, None));
        assert_eq!(body(Html, "input", "disabled", false), (None, None));
        assert_eq!(
            body(Jsx, "a", "onClick", false),
            (some("onClick={$0}"), some("MouseEventHandler"))
        );
        assert_eq!(body(Html, "a", "onclick", false).0, some("onclick=\"$0\""));
        assert_eq!(
            body(Astro, "a", "class:list", false).0,
            some("class:list={$0}")
        );
    }

    #[test]
    fn values_and_elements() {
        let value = |tag, attr| MarkupContext::AttrValue { tag, attr };
        let input = words(Dialect::Html, value("input", "type"), "");
        assert_eq!(input[..2], ["text", "email"]);
        assert_eq!(
            words(Dialect::Html, value("button", "type"), ""),
            ["button", "submit", "reset"]
        );
        assert_eq!(
            words(Dialect::Jsx, value("form", "autoComplete"), "current"),
            ["current-password"]
        );
        assert!(words(Dialect::Html, value("a", "href"), "").is_empty());

        let body = |dialect, name| {
            let rows = candidates(dialect, MarkupContext::Text, name, false);
            (rows[0].word.clone(), rows[0].insert_text.clone().unwrap())
        };
        assert_eq!(
            body(Dialect::Jsx, "h1"),
            ("h1".into(), "<h1>$0</h1>".into())
        );
        assert_eq!(body(Dialect::Html, "br").1, "<br>");
        assert_eq!(body(Dialect::Jsx, "br").1, "<br />");
        assert!(words(Dialect::Jsx, MarkupContext::Code, "h1").is_empty());
        let component = MarkupContext::AttrName { tag: "Card" };
        assert!(words(Dialect::Jsx, component, "cla").is_empty());
    }

    #[test]
    fn the_table_has_no_repeated_nor_unknown_names() {
        let mut names: Vec<_> = ELEMENTS.iter().map(|(name, _)| name).collect();
        names.sort_unstable();
        assert!(names.windows(2).all(|w| w[0] != w[1]));
        let known: Vec<&str> = ELEMENTS
            .iter()
            .map(|(_, attrs)| *attrs)
            .chain([GLOBAL, ASTRO])
            .flat_map(str::split_whitespace)
            .map(|a| a.trim_end_matches(['!', '{']))
            .collect();
        for (html, _) in JSX_NAMES {
            assert!(known.contains(html), "{html}");
        }
        for (tag, attr, _) in VALUES {
            assert!(known.contains(attr), "{attr}");
            assert!(*tag == "*" || names.contains(&tag), "{tag}");
        }
    }
}
