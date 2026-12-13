//! Node / Element / Document bindings.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use smiley_js::object::{CallInfo, Obj, ObjKind, Prop, PropKey, PropVal, CONFIGURABLE, DEFAULT_FLAGS, HIDDEN};
use smiley_js::value::{ObjId, Value};
use smiley_js::vm::{JsResult, Vm};

use super::*;
use crate::css::selectors::{self, Selector, State};
use crate::dom::{collapse_ws, Element};

// ---------------------------------------------------------------- interfaces

struct Iface {
    name: &'static str,
    parent: &'static str,
    tags: &'static [&'static str],
}

const IFACES: &[Iface] = &[
    Iface { name: "Node", parent: "EventTarget", tags: &[] },
    Iface { name: "Element", parent: "Node", tags: &[] },
    Iface { name: "HTMLElement", parent: "Element", tags: &["abbr", "address", "article", "aside", "b", "bdi", "bdo", "cite", "code", "dd", "dfn", "dt", "em", "figcaption", "figure", "footer", "header", "hgroup", "i", "kbd", "main", "mark", "nav", "noscript", "rp", "rt", "ruby", "s", "samp", "section", "small", "strong", "sub", "summary", "sup", "u", "var", "wbr", "center", "font", "tt", "big", "strike", "nobr"] },
    Iface { name: "SVGElement", parent: "Element", tags: &[] },
    Iface { name: "SVGGraphicsElement", parent: "SVGElement", tags: &[] },
    Iface { name: "SVGSVGElement", parent: "SVGGraphicsElement", tags: &[] },
    Iface { name: "HTMLUnknownElement", parent: "HTMLElement", tags: &[] },
    Iface { name: "HTMLDivElement", parent: "HTMLElement", tags: &["div"] },
    Iface { name: "HTMLSpanElement", parent: "HTMLElement", tags: &["span"] },
    Iface { name: "HTMLAnchorElement", parent: "HTMLElement", tags: &["a"] },
    Iface { name: "HTMLAreaElement", parent: "HTMLElement", tags: &["area"] },
    Iface { name: "HTMLImageElement", parent: "HTMLElement", tags: &["img"] },
    Iface { name: "HTMLPictureElement", parent: "HTMLElement", tags: &["picture"] },
    Iface { name: "HTMLInputElement", parent: "HTMLElement", tags: &["input"] },
    Iface { name: "HTMLButtonElement", parent: "HTMLElement", tags: &["button"] },
    Iface { name: "HTMLFormElement", parent: "HTMLElement", tags: &["form"] },
    Iface { name: "HTMLSelectElement", parent: "HTMLElement", tags: &["select"] },
    Iface { name: "HTMLOptionElement", parent: "HTMLElement", tags: &["option"] },
    Iface { name: "HTMLOptGroupElement", parent: "HTMLElement", tags: &["optgroup"] },
    Iface { name: "HTMLTextAreaElement", parent: "HTMLElement", tags: &["textarea"] },
    Iface { name: "HTMLLabelElement", parent: "HTMLElement", tags: &["label"] },
    Iface { name: "HTMLFieldSetElement", parent: "HTMLElement", tags: &["fieldset"] },
    Iface { name: "HTMLLegendElement", parent: "HTMLElement", tags: &["legend"] },
    Iface { name: "HTMLParagraphElement", parent: "HTMLElement", tags: &["p"] },
    Iface { name: "HTMLHeadingElement", parent: "HTMLElement", tags: &["h1", "h2", "h3", "h4", "h5", "h6"] },
    Iface { name: "HTMLUListElement", parent: "HTMLElement", tags: &["ul"] },
    Iface { name: "HTMLOListElement", parent: "HTMLElement", tags: &["ol"] },
    Iface { name: "HTMLLIElement", parent: "HTMLElement", tags: &["li"] },
    Iface { name: "HTMLDListElement", parent: "HTMLElement", tags: &["dl"] },
    Iface { name: "HTMLTableElement", parent: "HTMLElement", tags: &["table"] },
    Iface { name: "HTMLTableRowElement", parent: "HTMLElement", tags: &["tr"] },
    Iface { name: "HTMLTableCellElement", parent: "HTMLElement", tags: &["td", "th"] },
    Iface { name: "HTMLTableSectionElement", parent: "HTMLElement", tags: &["thead", "tbody", "tfoot"] },
    Iface { name: "HTMLTableCaptionElement", parent: "HTMLElement", tags: &["caption"] },
    Iface { name: "HTMLTableColElement", parent: "HTMLElement", tags: &["col", "colgroup"] },
    Iface { name: "HTMLScriptElement", parent: "HTMLElement", tags: &["script"] },
    Iface { name: "HTMLStyleElement", parent: "HTMLElement", tags: &["style"] },
    Iface { name: "HTMLLinkElement", parent: "HTMLElement", tags: &["link"] },
    Iface { name: "HTMLMetaElement", parent: "HTMLElement", tags: &["meta"] },
    Iface { name: "HTMLBaseElement", parent: "HTMLElement", tags: &["base"] },
    Iface { name: "HTMLHeadElement", parent: "HTMLElement", tags: &["head"] },
    Iface { name: "HTMLBodyElement", parent: "HTMLElement", tags: &["body"] },
    Iface { name: "HTMLHtmlElement", parent: "HTMLElement", tags: &["html"] },
    Iface { name: "HTMLTitleElement", parent: "HTMLElement", tags: &["title"] },
    Iface { name: "HTMLBRElement", parent: "HTMLElement", tags: &["br"] },
    Iface { name: "HTMLHRElement", parent: "HTMLElement", tags: &["hr"] },
    Iface { name: "HTMLPreElement", parent: "HTMLElement", tags: &["pre", "listing", "xmp"] },
    Iface { name: "HTMLQuoteElement", parent: "HTMLElement", tags: &["blockquote", "q"] },
    Iface { name: "HTMLIFrameElement", parent: "HTMLElement", tags: &["iframe"] },
    Iface { name: "HTMLEmbedElement", parent: "HTMLElement", tags: &["embed"] },
    Iface { name: "HTMLObjectElement", parent: "HTMLElement", tags: &["object"] },
    Iface { name: "HTMLCanvasElement", parent: "HTMLElement", tags: &["canvas"] },
    Iface { name: "HTMLTemplateElement", parent: "HTMLElement", tags: &["template"] },
    Iface { name: "HTMLMediaElement", parent: "HTMLElement", tags: &[] },
    Iface { name: "HTMLVideoElement", parent: "HTMLMediaElement", tags: &["video"] },
    Iface { name: "HTMLAudioElement", parent: "HTMLMediaElement", tags: &["audio"] },
    Iface { name: "HTMLSourceElement", parent: "HTMLElement", tags: &["source"] },
    Iface { name: "HTMLTrackElement", parent: "HTMLElement", tags: &["track"] },
    Iface { name: "HTMLDialogElement", parent: "HTMLElement", tags: &["dialog"] },
    Iface { name: "HTMLDetailsElement", parent: "HTMLElement", tags: &["details"] },
    Iface { name: "HTMLSlotElement", parent: "HTMLElement", tags: &["slot"] },
    Iface { name: "HTMLTimeElement", parent: "HTMLElement", tags: &["time"] },
    Iface { name: "HTMLDataElement", parent: "HTMLElement", tags: &["data"] },
    Iface { name: "HTMLProgressElement", parent: "HTMLElement", tags: &["progress"] },
    Iface { name: "HTMLMeterElement", parent: "HTMLElement", tags: &["meter"] },
    Iface { name: "HTMLOutputElement", parent: "HTMLElement", tags: &["output"] },
    Iface { name: "HTMLMapElement", parent: "HTMLElement", tags: &["map"] },
    Iface { name: "HTMLModElement", parent: "HTMLElement", tags: &["ins", "del"] },
    Iface { name: "HTMLMenuElement", parent: "HTMLElement", tags: &["menu"] },
    Iface { name: "CharacterData", parent: "Node", tags: &[] },
    Iface { name: "Text", parent: "CharacterData", tags: &[] },
    Iface { name: "Comment", parent: "CharacterData", tags: &[] },
    Iface { name: "CDATASection", parent: "Text", tags: &[] },
    Iface { name: "ProcessingInstruction", parent: "CharacterData", tags: &[] },
    Iface { name: "Attr", parent: "Node", tags: &[] },
    Iface { name: "Document", parent: "Node", tags: &[] },
    Iface { name: "HTMLDocument", parent: "Document", tags: &[] },
    Iface { name: "DocumentFragment", parent: "Node", tags: &[] },
    Iface { name: "ShadowRoot", parent: "DocumentFragment", tags: &[] },
    Iface { name: "DocumentType", parent: "Node", tags: &[] },
];

fn illegal_ctor(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    vm.throw_type("Illegal constructor")
}

/// `new DocumentFragment()` / `new Text(data)` / `new Comment(data)` (revslider's sr7 uses them).
fn node_ctor(vm: &mut Vm, info: &CallInfo, a: &[Value]) -> JsResult<Value> {
    if matches!(info.new_target, Value::Undefined) {
        return vm.throw_type("Failed to construct: Please use the 'new' operator");
    }
    let data = match a.first() {
        None | Some(Value::Undefined) => String::new(),
        Some(v) => to_str(vm, v)?,
    };
    let h = host(vm);
    let n = match info.data {
        1 => h.doc.create_fragment(),
        2 => h.doc.create_text(&data),
        _ => h.doc.create_comment(&data),
    };
    Ok(wrap(vm, n))
}

/// `new HTMLElement()` via `super()` in a custom element class.
fn html_element_ctor(vm: &mut Vm, info: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let Value::Object(nt) = info.new_target.clone() else { return vm.throw_type("Illegal constructor") };
    let proto = vm.get(nt, PropKey::Atom(smiley_js::atoms::a::PROTOTYPE))?;
    let up = host(vm).upgrading;
    let node = if up != NONE {
        host(vm).upgrading = NONE;
        up
    } else {
        // look up the tag registered for this class
        let tag = Script::call_global(vm, "__tagForClass", &[Value::Object(nt)]);
        let tag = match tag {
            Some(Value::String(s)) => String::from(s.as_str()),
            _ => return vm.throw_type("Illegal constructor"),
        };
        host(vm).doc.create_element(&tag)
    };
    let w = wrap(vm, node);
    if let (Value::Object(wo), Value::Object(p)) = (&w, proto) {
        vm.obj_mut(*wo).proto = Some(p);
    }
    Ok(w)
}

pub fn init(vm: &mut Vm) {
    let g = vm.global;
    let op = ObjId(vm.intr.object_proto);
    // EventTarget (methods come from the prelude)
    let etp = vm.new_object_with_proto(Some(op));
    let etc = vm.new_native("EventTarget", 0, event_target_ctor, 0, true);
    link_ctor(vm, etc, etp, "EventTarget");
    let mut names: Vec<(&'static str, ObjId)> = alloc::vec![("EventTarget", etp)];
    let mut protos = Protos { event_target: etp.0, ..Protos::default() };
    for f in IFACES {
        let parent = names.iter().find(|(n, _)| *n == f.parent).map(|x| x.1).unwrap_or(etp);
        let p = vm.new_object_with_proto(Some(parent));
        let ctor_fn: smiley_js::NativeFn = match f.name {
            "HTMLElement" => html_element_ctor,
            "DocumentFragment" | "Text" | "Comment" => node_ctor,
            _ => illegal_ctor,
        };
        let data = match f.name { "DocumentFragment" => 1, "Text" => 2, _ => 3 };
        let c = vm.new_native(f.name, 0, ctor_fn, data, true);
        // constructors inherit (for `class X extends HTMLElement` super lookups)
        if let Some((_, pc)) = names.iter().find(|(n, _)| *n == f.parent) {
            if let Some(Prop { val: PropVal::Data(Value::Object(pctor)), .. }) = vm.obj(*pc).props.get(&PropKey::Atom(smiley_js::atoms::a::CONSTRUCTOR)).map(|p| p.cloned()) {
                vm.obj_mut(c).proto = Some(pctor);
            }
        }
        link_ctor(vm, c, p, f.name);
        names.push((f.name, p));
        for t in f.tags {
            protos.by_tag.push((t, p.0));
        }
        match f.name {
            "Node" => protos.node = p.0,
            "Element" => protos.element = p.0,
            "HTMLElement" => {
                protos.html_element = p.0;
                protos.html_element_ctor = c.0;
            }
            "SVGElement" => protos.svg_element = p.0,
            "Text" => protos.text = p.0,
            "Comment" => protos.comment = p.0,
            "HTMLDocument" => protos.document = p.0,
            "DocumentFragment" => protos.fragment = p.0,
            "DocumentType" => protos.doctype = p.0,
            "HTMLUnknownElement" => protos.unknown = p.0,
            _ => {}
        }
    }
    let find = |n: &str| names.iter().find(|(x, _)| *x == n).map(|x| x.1).unwrap();
    let node_p = find("Node");
    let el_p = find("Element");
    let html_p = find("HTMLElement");
    let doc_p = find("Document");
    let cd_p = find("CharacterData");
    let text_p = find("Text");
    let frag_p = find("DocumentFragment");
    // node constants
    for (k, v) in [("ELEMENT_NODE", 1.0), ("TEXT_NODE", 3.0), ("COMMENT_NODE", 8.0), ("DOCUMENT_NODE", 9.0), ("DOCUMENT_TYPE_NODE", 10.0), ("DOCUMENT_FRAGMENT_NODE", 11.0), ("DOCUMENT_POSITION_DISCONNECTED", 1.0), ("DOCUMENT_POSITION_PRECEDING", 2.0), ("DOCUMENT_POSITION_FOLLOWING", 4.0), ("DOCUMENT_POSITION_CONTAINS", 8.0), ("DOCUMENT_POSITION_CONTAINED_BY", 16.0)] {
        let key = vm.key_str(k);
        vm.obj_mut(node_p).props.insert(key, Prop::data(Value::Number(v), 0));
        if let Some(Prop { val: PropVal::Data(Value::Object(nc)), .. }) = vm.obj(node_p).props.get(&PropKey::Atom(smiley_js::atoms::a::CONSTRUCTOR)).map(|p| p.cloned()) {
            vm.obj_mut(nc).props.insert(key, Prop::data(Value::Number(v), 0));
        }
    }
    // ---- Node
    let node_props: &[(&str, u32, bool)] = &[
        ("nodeType", 0, false),
        ("nodeName", 1, false),
        ("nodeValue", 2, true),
        ("textContent", 3, true),
        ("parentNode", 4, false),
        ("parentElement", 5, false),
        ("childNodes", 6, false),
        ("firstChild", 7, false),
        ("lastChild", 8, false),
        ("previousSibling", 9, false),
        ("nextSibling", 10, false),
        ("ownerDocument", 11, false),
        ("isConnected", 12, false),
        ("baseURI", 13, false),
    ];
    for (n, d, w) in node_props {
        def_accessor(vm, node_p, n, prop_get, if *w { Some(prop_set) } else { None }, *d);
    }
    let node_methods: &[(&str, u32, u32)] = &[
        ("appendChild", 1, 0),
        ("insertBefore", 2, 1),
        ("removeChild", 1, 2),
        ("replaceChild", 2, 3),
        ("cloneNode", 0, 4),
        ("contains", 1, 5),
        ("hasChildNodes", 0, 6),
        ("getRootNode", 0, 7),
        ("isEqualNode", 1, 8),
        ("normalize", 0, 9),
        ("compareDocumentPosition", 1, 10),
        ("isSameNode", 1, 11),
    ];
    for (n, l, d) in node_methods {
        def_method(vm, node_p, n, *l, method, *d);
    }
    // ---- CharacterData / Text
    def_accessor(vm, cd_p, "data", prop_get, Some(prop_set), 130);
    def_accessor(vm, cd_p, "length", prop_get, None, 131);
    def_accessor(vm, text_p, "wholeText", prop_get, None, 132);
    def_method(vm, cd_p, "appendData", 1, method, 110);
    def_method(vm, text_p, "splitText", 1, method, 111);
    // ChildNode / ParentNode mixins on CharacterData too
    for (n, d) in [("remove", 36u32), ("before", 34), ("after", 35), ("replaceWith", 37)] {
        def_method(vm, cd_p, n, 0, method, d);
    }
    // ---- Element
    let el_props: &[(&str, u32, bool)] = &[
        ("tagName", 20, false),
        ("id", 21, true),
        ("className", 22, true),
        ("classList", 23, false),
        ("attributes", 24, false),
        ("innerHTML", 25, true),
        ("outerHTML", 26, true),
        ("children", 28, false),
        ("childElementCount", 29, false),
        ("firstElementChild", 30, false),
        ("lastElementChild", 31, false),
        ("previousElementSibling", 32, false),
        ("nextElementSibling", 33, false),
        ("clientWidth", 36, false),
        ("clientHeight", 37, false),
        ("scrollWidth", 43, false),
        ("scrollHeight", 44, false),
        ("scrollTop", 45, true),
        ("scrollLeft", 46, true),
        ("localName", 48, false),
        ("namespaceURI", 49, false),
        ("shadowRoot", 50, false),
        ("clientTop", 51, false),
        ("clientLeft", 52, false),
        ("slot", 53, true),
    ];
    for (n, d, w) in el_props {
        def_accessor(vm, el_p, n, prop_get, if *w { Some(prop_set) } else { None }, *d);
    }
    let html_props: &[(&str, u32, bool)] = &[
        ("innerText", 27, true),
        ("outerText", 27, false),
        ("style", 34, true),
        ("dataset", 35, false),
        ("offsetWidth", 38, false),
        ("offsetHeight", 39, false),
        ("offsetTop", 40, false),
        ("offsetLeft", 41, false),
        ("offsetParent", 42, false),
        ("hidden", 47, true),
        ("value", 60, true),
        ("checked", 61, true),
        ("selected", 62, true),
        ("selectedIndex", 63, true),
        ("options", 64, false),
        ("form", 65, false),
        ("elements", 66, false),
        ("length", 67, false),
        ("defaultValue", 68, true),
        ("defaultChecked", 69, true),
        ("content", 71, false),
        ("text", 72, true),
        ("naturalWidth", 73, false),
        ("naturalHeight", 74, false),
        ("complete", 75, false),
        ("currentSrc", 76, false),
        ("validity", 78, false),
        ("files", 79, false),
        ("selectionStart", 80, true),
        ("selectionEnd", 80, true),
        ("sheet", 81, false),
        ("contentWindow", 82, false),
        ("contentDocument", 140, false),
        ("isContentEditable", 83, false),
        ("labels", 84, false),
        ("tBodies", 85, false),
        ("rows", 86, false),
        ("cells", 87, false),
        ("valueAsNumber", 88, true),
        ("indeterminate", 89, true),
        ("paused", 90, false),
        ("readyState", 91, false),
        ("currentTime", 92, true),
        ("duration", 93, false),
        ("volume", 94, true),
        ("muted", 95, true),
        ("videoWidth", 96, false),
        ("videoHeight", 96, false),
        ("validationMessage", 97, false),
        ("willValidate", 98, false),
    ];
    for (n, d, w) in html_props {
        def_accessor(vm, html_p, n, prop_get, if *w { Some(prop_set) } else { None }, *d);
    }
    // style / dataset / offset* also for SVG elements
    let svg_p = ObjId(protos.svg_element);
    def_accessor(vm, svg_p, "style", prop_get, Some(prop_set), 34);
    def_accessor(vm, svg_p, "dataset", prop_get, None, 35);
    // reflected attributes
    for (i, r) in REFLECT.iter().enumerate() {
        def_accessor(vm, html_p, r.0, reflect_get, Some(reflect_set), i as u32);
    }
    let el_methods: &[(&str, u32, u32)] = &[
        ("getAttribute", 1, 20),
        ("setAttribute", 2, 21),
        ("removeAttribute", 1, 22),
        ("hasAttribute", 1, 23),
        ("toggleAttribute", 1, 24),
        ("getAttributeNames", 0, 25),
        ("querySelector", 1, 26),
        ("querySelectorAll", 1, 27),
        ("getElementsByTagName", 1, 28),
        ("getElementsByClassName", 1, 29),
        ("closest", 1, 30),
        ("matches", 1, 31),
        ("webkitMatchesSelector", 1, 31),
        ("msMatchesSelector", 1, 31),
        ("append", 0, 32),
        ("prepend", 0, 33),
        ("before", 0, 34),
        ("after", 0, 35),
        ("remove", 0, 36),
        ("replaceWith", 0, 37),
        ("replaceChildren", 0, 38),
        ("insertAdjacentHTML", 2, 39),
        ("insertAdjacentElement", 2, 40),
        ("insertAdjacentText", 2, 41),
        ("getBoundingClientRect", 0, 42),
        ("getClientRects", 0, 43),
        ("scrollIntoView", 0, 44),
        ("scrollTo", 0, 45),
        ("scroll", 0, 45),
        ("scrollBy", 0, 65),
        ("attachShadow", 1, 49),
        ("hasAttributes", 0, 51),
        ("getAttributeNS", 2, 52),
        ("setAttributeNS", 3, 53),
        ("removeAttributeNS", 2, 54),
        ("hasAttributeNS", 2, 55),
        ("requestFullscreen", 0, 56),
        ("setPointerCapture", 1, 57),
        ("releasePointerCapture", 1, 57),
        ("hasPointerCapture", 1, 58),
    ];
    for (n, l, d) in el_methods {
        def_method(vm, el_p, n, *l, method, *d);
    }
    let html_methods: &[(&str, u32, u32)] = &[
        ("focus", 0, 46),
        ("blur", 0, 47),
        ("click", 0, 48),
        ("select", 0, 59),
        ("setSelectionRange", 2, 57),
        ("setCustomValidity", 1, 57),
        ("submit", 0, 86),
        ("requestSubmit", 0, 60),
        ("reset", 0, 61),
        ("checkValidity", 0, 62),
        ("reportValidity", 0, 62),
        ("getContext", 1, 63),
        ("toDataURL", 0, 64),
        ("play", 0, 65),
        ("pause", 0, 57),
        ("load", 0, 57),
        ("canPlayType", 1, 66),
        ("showModal", 0, 67),
        ("show", 0, 67),
        ("close", 0, 68),
        ("item", 1, 69),
        ("namedItem", 1, 70),
        ("add", 1, 71),
        ("stepUp", 0, 57),
        ("stepDown", 0, 57),
        ("showPicker", 0, 57),
        ("decode", 0, 72),
    ];
    for (n, l, d) in html_methods {
        def_method(vm, html_p, n, *l, method, *d);
    }
    // ---- DocumentFragment: querySelector etc.
    for (n, l, d) in [("querySelector", 1u32, 26u32), ("querySelectorAll", 1, 27), ("getElementById", 1, 80), ("append", 0, 32), ("prepend", 0, 33), ("replaceChildren", 0, 38)] {
        def_method(vm, frag_p, n, l, method, d);
    }
    def_accessor(vm, frag_p, "children", prop_get, None, 28);
    def_accessor(vm, frag_p, "firstElementChild", prop_get, None, 30);
    def_accessor(vm, frag_p, "lastElementChild", prop_get, None, 31);
    def_accessor(vm, frag_p, "childElementCount", prop_get, None, 29);
    def_accessor(vm, frag_p, "innerHTML", prop_get, Some(prop_set), 25);
    // no `host` / `mode` here: a plain fragment has neither (the old getter answered the
    // fragment itself with no setter, so ShadyDOM's `root.host = el` was lost and YouTube
    // appended the fragment into itself). Our shadow root is the host element: reflect_get.
    // ---- Document
    let doc_props: &[(&str, u32, bool)] = &[
        ("documentElement", 100, false),
        ("head", 101, false),
        ("body", 102, true),
        ("title", 103, true),
        ("readyState", 104, false),
        ("cookie", 105, true),
        ("URL", 106, false),
        ("documentURI", 106, false),
        ("referrer", 107, false),
        ("domain", 108, true),
        ("defaultView", 109, false),
        ("activeElement", 110, false),
        ("forms", 111, false),
        ("images", 112, false),
        ("links", 113, false),
        ("scripts", 114, false),
        ("visibilityState", 115, false),
        ("hidden", 116, false),
        ("characterSet", 117, false),
        ("charset", 117, false),
        ("inputEncoding", 117, false),
        ("compatMode", 118, false),
        ("currentScript", 119, false),
        ("doctype", 121, false),
        ("fullscreenElement", 122, false),
        ("scrollingElement", 123, false),
        ("lastModified", 125, false),
        ("dir", 126, true),
        ("children", 28, false),
        ("firstElementChild", 30, false),
        ("lastElementChild", 31, false),
        ("childElementCount", 29, false),
        ("pointerLockElement", 122, false),
        ("designMode", 127, true),
        ("contentType", 128, false),
        ("embeds", 129, false),
        ("plugins", 129, false),
    ];
    for (n, d, w) in doc_props {
        def_accessor(vm, doc_p, n, prop_get, if *w { Some(prop_set) } else { None }, *d);
    }
    let doc_methods: &[(&str, u32, u32)] = &[
        ("getElementById", 1, 80),
        ("createElement", 1, 81),
        ("createElementNS", 2, 82),
        ("createTextNode", 1, 83),
        ("createComment", 1, 84),
        ("createDocumentFragment", 0, 85),
        ("querySelector", 1, 26),
        ("querySelectorAll", 1, 27),
        ("getElementsByTagName", 1, 28),
        ("getElementsByClassName", 1, 29),
        ("getElementsByName", 1, 95),
        ("elementFromPoint", 2, 88),
        ("elementsFromPoint", 2, 96),
        ("write", 1, 89),
        ("writeln", 1, 97),
        ("open", 0, 98),
        ("close", 0, 90),
        ("importNode", 2, 91),
        ("adoptNode", 1, 92),
        ("hasFocus", 0, 93),
        ("execCommand", 1, 94),
        ("queryCommandSupported", 1, 94),
        ("append", 0, 32),
        ("prepend", 0, 33),
        ("exitFullscreen", 0, 56),
    ];
    for (n, l, d) in doc_methods {
        def_method(vm, doc_p, n, *l, method, *d);
    }
    // style / token list / dataset prototypes
    let sdp = vm.new_object_with_proto(Some(op));
    let sdc = vm.new_native("CSSStyleDeclaration", 0, illegal_ctor, 0, true);
    link_ctor(vm, sdc, sdp, "CSSStyleDeclaration");
    def_method(vm, sdp, "setProperty", 2, super::style::style_method, 0);
    def_method(vm, sdp, "getPropertyValue", 1, super::style::style_method, 1);
    def_method(vm, sdp, "removeProperty", 1, super::style::style_method, 2);
    def_method(vm, sdp, "getPropertyPriority", 1, super::style::style_method, 3);
    def_method(vm, sdp, "item", 1, super::style::style_method, 4);
    protos.style_decl = sdp.0;
    let tlp = vm.new_object_with_proto(Some(op));
    let tlc = vm.new_native("DOMTokenList", 0, illegal_ctor, 0, true);
    link_ctor(vm, tlc, tlp, "DOMTokenList");
    for (n, d) in [("add", 0u32), ("remove", 1), ("toggle", 2), ("contains", 3), ("replace", 4), ("item", 5), ("forEach", 6), ("toString", 7), ("supports", 8), ("entries", 9), ("keys", 10), ("values", 11)] {
        def_method(vm, tlp, n, 1, super::style::classlist_method, d);
    }
    let values_fn = vm.get(tlp, vm.atoms.lookup("values").map(PropKey::Atom).unwrap()).unwrap_or(Value::Undefined);
    vm.obj_mut(tlp).props.insert(PropKey::Sym(smiley_js::vm::sym::ITERATOR), Prop::data(values_fn, HIDDEN));
    def_accessor(vm, tlp, "length", super::style::classlist_get, None, 0);
    def_accessor(vm, tlp, "value", super::style::classlist_get, Some(super::style::classlist_set), 1);
    protos.token_list = tlp.0;
    let dsp = vm.new_object_with_proto(Some(op));
    // pages test `el.dataset instanceof DOMStringMap` (Facebook's resource loader did, and
    // threw: its async stylesheets were then never switched on)
    let dsc = vm.new_native("DOMStringMap", 0, illegal_ctor, 0, true);
    link_ctor(vm, dsc, dsp, "DOMStringMap");
    protos.dom_string_map = dsp.0;
    // NodeList / HTMLCollection: arrays with item()
    let ap = ObjId(vm.intr.array_proto);
    let nlp = vm.new_object_with_proto(Some(ap));
    let nlc = vm.new_native("NodeList", 0, illegal_ctor, 0, true);
    link_ctor(vm, nlc, nlp, "NodeList");
    let hcc = vm.new_native("HTMLCollection", 0, illegal_ctor, 0, true);
    let k = vm.key_str("HTMLCollection");
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(hcc), HIDDEN));
    vm.obj_mut(hcc).props.insert(PropKey::Atom(smiley_js::atoms::a::PROTOTYPE), Prop::data(Value::Object(nlp), 0));
    def_method(vm, nlp, "item", 1, list_item, 0);
    def_method(vm, nlp, "namedItem", 1, list_item, 1);
    protos.node_list = nlp.0;
    // global object is a Window (EventTarget)
    let wp = vm.new_object_with_proto(Some(etp));
    let wc = vm.new_native("Window", 0, illegal_ctor, 0, true);
    link_ctor(vm, wc, wp, "Window");
    vm.obj_mut(g).proto = Some(wp);
    host(vm).protos = protos;
    let _ = frag_p;
}

fn link_ctor(vm: &mut Vm, c: ObjId, p: ObjId, name: &str) {
    vm.obj_mut(c).props.insert(PropKey::Atom(smiley_js::atoms::a::PROTOTYPE), Prop::data(Value::Object(p), 0));
    vm.obj_mut(p).props.insert(PropKey::Atom(smiley_js::atoms::a::CONSTRUCTOR), Prop::data(Value::Object(c), HIDDEN));
    vm.obj_mut(p).props.insert(PropKey::Sym(smiley_js::vm::sym::TO_STRING_TAG), Prop::data(Value::str(name), CONFIGURABLE));
    let g = vm.global;
    let k = vm.key_str(name);
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(c), HIDDEN));
}

fn event_target_ctor(vm: &mut Vm, info: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let p = vm.proto_from_ctor(&info.new_target, vm.intr.object_proto)?;
    Ok(Value::Object(vm.new_object_with_proto(Some(p))))
}

fn list_item(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let a0 = arg(args, 0);
    if info.data == 0 {
        let v = vm.get_elem(&info.this, &a0)?;
        return Ok(if v.is_undefined() { Value::Null } else { v });
    }
    let name = vm.to_rust_string(&a0)?;
    let items = vm.array_like_to_vec(&info.this)?;
    for it in items {
        if let Some(n) = node_of(vm, &it) {
            let h = host(vm);
            if h.doc.attr(n, "id") == Some(name.as_str()) || h.doc.attr(n, "name") == Some(name.as_str()) {
                return Ok(it);
            }
        }
    }
    Ok(Value::Null)
}

/// Array of wrappers with the NodeList prototype.
pub fn node_list(vm: &mut Vm, nodes: Vec<NodeId>) -> Value {
    let mut v = Vec::with_capacity(nodes.len());
    for n in nodes {
        v.push(wrap(vm, n));
    }
    let a = vm.new_array(v);
    let p = host(vm).protos.node_list;
    vm.obj_mut(a).proto = Some(ObjId(p));
    Value::Object(a)
}

// ---------------------------------------------------------------- reflected attributes

#[derive(Clone, Copy, PartialEq)]
enum RK {
    Str,
    Url,
    Bool,
    Int(i32),
    /// numbers with 0 default (width/height fall back to layout size)
    Size,
}

const REFLECT: &[(&str, &str, RK)] = &[
    ("title", "title", RK::Str),
    ("lang", "lang", RK::Str),
    ("dir", "dir", RK::Str),
    ("name", "name", RK::Str),
    ("type", "type", RK::Str),
    ("placeholder", "placeholder", RK::Str),
    ("href", "href", RK::Url),
    ("src", "src", RK::Url),
    ("alt", "alt", RK::Str),
    ("rel", "rel", RK::Str),
    ("target", "target", RK::Str),
    ("action", "action", RK::Url),
    ("method", "method", RK::Str),
    ("htmlFor", "for", RK::Str),
    ("content", "content", RK::Str),
    ("charset", "charset", RK::Str),
    ("media", "media", RK::Str),
    ("autocomplete", "autocomplete", RK::Str),
    ("pattern", "pattern", RK::Str),
    ("accept", "accept", RK::Str),
    ("download", "download", RK::Str),
    ("crossOrigin", "crossorigin", RK::Str),
    ("integrity", "integrity", RK::Str),
    ("referrerPolicy", "referrerpolicy", RK::Str),
    ("width", "width", RK::Size),
    ("height", "height", RK::Size),
    ("tabIndex", "tabindex", RK::Int(-1)),
    ("maxLength", "maxlength", RK::Int(-1)),
    ("minLength", "minlength", RK::Int(-1)),
    ("min", "min", RK::Str),
    ("max", "max", RK::Str),
    ("step", "step", RK::Str),
    ("rows", "rows", RK::Int(2)),
    ("cols", "cols", RK::Int(20)),
    ("colSpan", "colspan", RK::Int(1)),
    ("rowSpan", "rowspan", RK::Int(1)),
    ("label", "label", RK::Str),
    ("srcset", "srcset", RK::Str),
    ("sizes", "sizes", RK::Str),
    ("loading", "loading", RK::Str),
    ("decoding", "decoding", RK::Str),
    ("enctype", "enctype", RK::Str),
    ("async", "async", RK::Bool),
    ("defer", "defer", RK::Bool),
    ("disabled", "disabled", RK::Bool),
    ("required", "required", RK::Bool),
    ("readOnly", "readonly", RK::Bool),
    ("multiple", "multiple", RK::Bool),
    ("autofocus", "autofocus", RK::Bool),
    ("noValidate", "novalidate", RK::Bool),
    ("open", "open", RK::Bool),
    ("controls", "controls", RK::Bool),
    ("autoplay", "autoplay", RK::Bool),
    ("loop", "loop", RK::Bool),
    ("noModule", "nomodule", RK::Bool),
    ("draggable", "draggable", RK::Bool),
    ("spellcheck", "spellcheck", RK::Bool),
    ("translate", "translate", RK::Str),
    ("contentEditable", "contenteditable", RK::Str),
    ("accessKey", "accesskey", RK::Str),
    ("inputMode", "inputmode", RK::Str),
    ("enterKeyHint", "enterkeyhint", RK::Str),
    ("role", "role", RK::Str),
    ("nonce", "nonce", RK::Str),
    ("poster", "poster", RK::Url),
    ("preload", "preload", RK::Str),
    ("wrap", "wrap", RK::Str),
    ("start", "start", RK::Int(1)),
    ("reversed", "reversed", RK::Bool),
    ("span", "span", RK::Int(1)),
    ("scope", "scope", RK::Str),
    ("headers", "headers", RK::Str),
    ("dateTime", "datetime", RK::Str),
    ("cite", "cite", RK::Url),
    ("hreflang", "hreflang", RK::Str),
    ("ping", "ping", RK::Str),
    ("hash", "href", RK::Str),
    ("pathname", "href", RK::Str),
    ("search", "href", RK::Str),
    ("host", "href", RK::Str),
    ("hostname", "href", RK::Str),
    ("protocol", "href", RK::Str),
    ("origin", "href", RK::Str),
    ("port", "href", RK::Str),
    ("formAction", "formaction", RK::Url),
    ("formMethod", "formmethod", RK::Str),
    ("inert", "inert", RK::Bool),
    ("popover", "popover", RK::Str),
];

fn url_part(url: &str, part: &str) -> String {
    let (scheme, rest) = match url.find("://") {
        Some(i) => (&url[..i + 1], &url[i + 3..]),
        None => ("", url),
    };
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let hostport = &rest[..host_end];
    let path_q = &rest[host_end..];
    let (path_q, hash) = match path_q.find('#') {
        Some(i) => (&path_q[..i], &path_q[i..]),
        None => (path_q, ""),
    };
    let (path, search) = match path_q.find('?') {
        Some(i) => (&path_q[..i], &path_q[i..]),
        None => (path_q, ""),
    };
    let (hostname, port) = match hostport.rfind(':') {
        Some(i) if !hostport.contains(']') || i > hostport.find(']').unwrap_or(0) => (&hostport[..i], &hostport[i + 1..]),
        _ => (hostport, ""),
    };
    String::from(match part {
        "hash" => {
            if hash.len() > 1 {
                hash
            } else {
                ""
            }
        }
        "pathname" => {
            if path.is_empty() {
                "/"
            } else {
                path
            }
        }
        "search" => {
            if search.len() > 1 {
                search
            } else {
                ""
            }
        }
        "host" => hostport,
        "hostname" => hostname,
        "port" => port,
        "protocol" => scheme,
        "origin" => return format!("{}//{}", scheme, hostport),
        _ => url,
    })
}

/// Reflected names every element really has; the rest belong to specific built-in tags only.
const GLOBAL_REFLECT: &[&str] = &["title", "lang", "dir", "tabIndex", "draggable", "spellcheck", "translate", "contentEditable", "accessKey", "inputMode", "enterKeyHint", "nonce", "role"];

/// All reflected attributes sit on HTMLElement.prototype here, but in browsers `async`,
/// `open`, `label`... exist only on their own tags. Libraries use those names freely
/// (YouTube's Polymer: `P.prototype.async = function...` threw "Illegal invocation"), so
/// for a plain object or a custom element they behave like ordinary properties.
fn reflect_plain(vm: &mut Vm, info: &CallInfo) -> bool {
    let Some(n) = node_of(vm, &info.this) else { return true };
    let js = REFLECT[info.data as usize].0;
    if GLOBAL_REFLECT.contains(&js) {
        return false;
    }
    let h = host(vm);
    matches!(h.doc.element(n), Some(e) if e.name.contains('-'))
}

fn reflect_get(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    if REFLECT[info.data as usize].0 == "host" {
        // flattened shadow DOM: the host element is its own shadow root
        if let Some(n) = node_of(vm, &info.this) {
            if host(vm).doc.attr(n, "data-shadow-root").is_some() {
                return Ok(wrap(vm, n));
            }
        }
    }
    if reflect_plain(vm, info) {
        return Ok(Value::Undefined);
    }
    let n = this_node(vm, info)?;
    let (js, attr, kind) = REFLECT[info.data as usize];
    if js == "content" && host(vm).doc.is_tag(n, "template") {
        // template.content is the fragment, not meta's content attribute (the reflection
        // shadowed it: Apple's lazy pictures threw "undefined is not a function")
        let ci = CallInfo { this: info.this.clone(), new_target: Value::Undefined, callee: info.callee, data: 71 };
        return prop_get(vm, &ci, &[]);
    }
    let h = host(vm);
    let v = h.doc.attr(n, attr).map(String::from);
    Ok(match kind {
        RK::Str => {
            if attr == "href" && js != "href" {
                let base = crate::frames::base_of(&h.doc, n, &h.base);
                let u = v.map(|x| crate::url::resolve(&base, &x)).unwrap_or_default();
                return Ok(Value::string(url_part(&u, js)));
            }
            if js == "type" {
                let tag = String::from(h.doc.tag(n));
                let d = match tag.as_str() {
                    "input" => "text",
                    "button" => "submit",
                    "script" => "",
                    "select" => {
                        if h.doc.attr(n, "multiple").is_some() {
                            "select-multiple"
                        } else {
                            "select-one"
                        }
                    }
                    "textarea" => "textarea",
                    _ => "",
                };
                let t = v.map(|x| x.to_ascii_lowercase()).unwrap_or_else(|| String::from(d));
                return Ok(Value::string(t));
            }
            if js == "method" {
                return Ok(Value::string(v.map(|x| x.to_ascii_lowercase()).unwrap_or_else(|| String::from("get"))));
            }
            Value::string(v.unwrap_or_default())
        }
        RK::Url => match v {
            Some(x) => {
                // a frame's elements resolve against the frame document's address
                let base = crate::frames::base_of(&h.doc, n, &h.base);
                Value::string(crate::url::resolve(&base, x.trim()))
            }
            None => Value::str(""),
        },
        RK::Bool => Value::Bool(v.is_some()),
        RK::Int(d) => Value::Number(v.and_then(|x| x.trim().parse::<i32>().ok()).unwrap_or(d) as f64),
        RK::Size => {
            if let Some(x) = v.and_then(|x| x.trim().trim_end_matches("px").parse::<f64>().ok()) {
                Value::Number(x)
            } else {
                let r = rect(vm, n);
                Value::Number(match r {
                    Some((_, _, w, hh)) => {
                        if js == "width" {
                            w as f64
                        } else {
                            hh as f64
                        }
                    }
                    None => 0.0,
                })
            }
        }
    })
}

fn reflect_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if reflect_plain(vm, info) {
        if let Value::Object(o) = info.this {
            let k = vm.key_str(REFLECT[info.data as usize].0);
            vm.define_data(o, k, arg(args, 0), DEFAULT_FLAGS);
        }
        return Ok(Value::Undefined);
    }
    let n = this_node(vm, info)?;
    let (js, attr, kind) = REFLECT[info.data as usize];
    let v = arg(args, 0);
    match kind {
        RK::Bool => {
            if v.truthy() {
                set_attr(vm, n, attr, "");
            } else {
                remove_attr(vm, n, attr);
            }
        }
        _ => {
            if attr == "href" && js != "href" {
                return Ok(Value::Undefined);
            }
            let s = vm.to_rust_string(&v)?;
            set_attr(vm, n, attr, &s);
        }
    }
    Ok(Value::Undefined)
}

// ---------------------------------------------------------------- helpers

pub fn set_attr(vm: &mut Vm, n: NodeId, name: &str, value: &str) {
    let name_l = if host(vm).doc.element(n).map(|e| e.foreign).unwrap_or(false) { String::from(name) } else { name.to_ascii_lowercase() };
    let old = host(vm).doc.attr(n, &name_l).map(String::from);
    host(vm).doc.set_attr(n, &name_l, value);
    after_attr(vm, n, &name_l, old);
}

pub fn remove_attr(vm: &mut Vm, n: NodeId, name: &str) {
    let name_l = name.to_ascii_lowercase();
    let old = host(vm).doc.attr(n, &name_l).map(String::from);
    if old.is_none() {
        return;
    }
    host(vm).doc.remove_attr(n, &name_l);
    after_attr(vm, n, &name_l, old);
}

fn after_attr(vm: &mut Vm, n: NodeId, name: &str, old: Option<String>) {
    let h = host(vm);
    let tag = String::from(h.doc.tag(n));
    // `media` / `disabled` switch a stylesheet on and off (`<link media=print onload="this.media='all'">`)
    if (tag == "link" && matches!(name, "href" | "rel" | "media" | "disabled")) || tag == "style" {
        if h.doc.is_connected(n) {
            h.out.styles_changed = true;
        }
    }
    if tag == "script" && name == "src" {
        maybe_load_script(vm, n);
    }
    if tag == "iframe" {
        let what = match name {
            "src" => 2,
            "srcdoc" => 3,
            _ => 5,
        };
        super::frame_diag(vm, n, what, &alloc::format!("a script sets the frame's {}", name));
        // a new srcdoc / an emptied src shows at once; a new address is loaded by the host
        // (`frames::take_loads` sees the changed src)
        if matches!(name, "src" | "srcdoc") && host(vm).doc.is_connected(n) {
            let h = host(vm);
            let page_url = h.url.clone();
            crate::frames::attach_one(&mut h.doc, n, &page_url);
        }
    }
    mo_note(vm, 1, n, Some(name), &[], &[]);
    // custom elements: attributeChangedCallback
    if tag.contains('-') {
        let t = wrap(vm, n);
        // the real old value matters: Polymer stops its attribute <-> property ping-pong
        // on `old === new` (always-null recursed until the stack overflowed on YouTube)
        let o = match old {
            Some(o) => Value::string(o),
            None => Value::Null,
        };
        Script::call_global(vm, "__attrChanged", &[t, Value::str(name), o]);
    }
}

/// A script reads a size or position: the layout must be of the document as it is now.
/// After a script changed the page (new elements, a style, a class), the host's last layout
/// is stale, and sizes of new elements would read 0 - a browser lays out again before
/// answering (a "forced reflow"); so does this, through the host's `PageCtx::reflow`.
/// L1.2: the result is kept (`DomHost::fresh`, across calls while the host's style epoch
/// stays), and the next reflow starts from it: only the changes logged since it count.
pub fn fresh_layout(vm: &mut Vm) {
    let h = host(vm);
    let Some(reflow) = h.reflow else { return };
    if h.is_worker {
        return;
    }
    let stale = h.layout.is_null() || h.styles.is_null() || unsafe { &*h.layout }.doc_gen != h.doc.generation;
    if !stale || h.doc.doc_element_of(h.doc.root) == NONE {
        return;
    }
    // the changes the styles in use do not know yet: those logged since the kept forced
    // reflow, or (the host's own styles) since the host's restyle emptied the logs
    let mark = h.fresh.as_ref().map(|f| f.mark).filter(|_| crate::reflow::MARKS.load(core::sync::atomic::Ordering::Relaxed)).unwrap_or((0, 0));
    // every change since that layout happened in a detached subtree (a tree built before it
    // is inserted, a removed branch worked on): the layout of the page still holds. Google's
    // search page and Facebook build their trees that way and measure in between.
    if !h.layout.is_null() && !h.styles.is_null() {
        let of = crate::layout::RectIndex::key(unsafe { &*h.layout });
        if h.layout_ok_gen == h.doc.generation && h.layout_ok_of == of {
            return;
        }
        let d = &h.doc;
        let touched = d.log_full
            || d.attr_log.get(mark.0..).map(|l| l.iter().any(|a| d.is_connected(a.node))).unwrap_or(true)
            || d.struct_log.get(mark.1..).map(|l| l.iter().any(|&(par, n)| (par != NONE && d.is_connected(par)) || (n != NONE && d.is_connected(n)))).unwrap_or(true);
        if !touched {
            h.layout_ok_gen = d.generation;
            h.layout_ok_of = of;
            return;
        }
    }
    // (a reflow never runs scripts, so the cell is free; if it is not, keep the old layout)
    let Ok(mut f) = unsafe { &*reflow }.try_borrow_mut() else { return };
    // the kept styles are handed over to be updated in place; its layout goes when the new one is
    // made (the new one takes its unchanged subtrees, S2), so until the answer the reads point at
    // the host's own again
    let (prev, kept_layout) = match h.fresh.take() {
        Some(fr) => {
            let Fresh { styles, layout, .. } = *fr;
            (Prev::Kept(styles, mark), Some(layout))
        }
        None if h.page_styles.is_null() => (Prev::None, None),
        None => (Prev::Page(unsafe { &*h.page_styles }), None),
    };
    h.layout = h.page_layout;
    h.styles = h.page_styles;
    let last: Option<&LayoutResult> = match kept_layout.as_ref() {
        Some(l) => Some(l),
        None if !h.page_layout.is_null() => Some(unsafe { &*h.page_layout }),
        None => None,
    };
    let got = f(&mut h.doc, prev, last);
    drop(kept_layout);
    drop(f);
    if let Some(r) = got {
        let d = &h.doc;
        let b = Box::new(Fresh { styles: r.styles, layout: r.layout, mark: (d.attr_log.len(), d.struct_log.len()), key: h.style_key, scroll_gen: d.scroll_gen, note: r.note });
        h.styles = &b.styles as *const Styles;
        h.layout = &b.layout as *const LayoutResult;
        h.fresh = Some(b);
    }
}

/// Rects of the layout in use through its rect index (L1.1; made on the first read of a
/// layout): `LayoutResult::rect_of`.
fn layout_rect(h: &mut DomHost, n: NodeId) -> Option<(f32, f32, f32, f32)> {
    if h.layout.is_null() {
        return None;
    }
    let lr = unsafe { &*h.layout };
    if !crate::layout::RECT_INDEX.load(core::sync::atomic::Ordering::Relaxed) {
        return lr.rect_of(n);
    }
    let key = crate::layout::RectIndex::key(lr);
    if h.rect_ix.as_ref().map(|ix| ix.of != key).unwrap_or(true) {
        h.rect_ix = Some(Box::new(crate::layout::RectIndex::new(lr)));
    }
    h.rect_ix.as_ref().and_then(|ix| ix.rect_of(lr, n))
}

/// `LayoutResult::scroll_metrics` of the layout in use through its rect index.
fn layout_metrics(h: &mut DomHost, n: NodeId) -> Option<(f32, f32, f32, f32)> {
    if h.layout.is_null() {
        return None;
    }
    let lr = unsafe { &*h.layout };
    if !crate::layout::RECT_INDEX.load(core::sync::atomic::Ordering::Relaxed) {
        return lr.scroll_metrics(&h.doc, n);
    }
    let key = crate::layout::RectIndex::key(lr);
    if h.rect_ix.as_ref().map(|ix| ix.of != key).unwrap_or(true) {
        h.rect_ix = Some(Box::new(crate::layout::RectIndex::new(lr)));
    }
    h.rect_ix.as_ref().and_then(|ix| ix.scroll_metrics(lr, &h.doc, n))
}

pub fn rect(vm: &mut Vm, n: NodeId) -> Option<(f32, f32, f32, f32)> {
    fresh_layout(vm);
    let h = host(vm);
    if h.layout.is_null() {
        return None;
    }
    let lr = unsafe { &*h.layout };
    let root = h.my_root();
    if n == h.doc.doc_element_of(root) || n == root {
        let full = if root == h.doc.root && lr.height > h.viewport.1 { lr.height } else { h.viewport.1 };
        return Some((0.0, 0.0, h.viewport.0, full));
    }
    // a frame realm: rectangles relative to the frame's viewport
    let (ox, oy) = h.frame_origin;
    layout_rect(h, n).map(|r| (r.0 - ox, r.1 - oy, r.2, r.3))
}

/// `offsetParent`: the nearest positioned ancestor (or a table cell / table), else the body;
/// None for the body / root element, fixed boxes and elements without a box.
fn offset_parent(vm: &mut Vm, n: NodeId) -> NodeId {
    fresh_layout(vm);
    let h = host(vm);
    let doc = &h.doc;
    let od = doc.owner_doc(n);
    let body = doc.body_of(od);
    if n == body || n == doc.doc_element_of(od) || h.layout.is_null() {
        return NONE;
    }
    let styles = if h.styles.is_null() { None } else { Some(unsafe { &*h.styles }) };
    let pos = |x: NodeId| styles.and_then(|s| s.get(x)).map(|s| s.position).unwrap_or(crate::css::style::Position::Static);
    if pos(n) == crate::css::style::Position::Fixed || (styles.is_some() && styles.and_then(|s| s.get(n)).map(|s| s.display == crate::css::style::Display::None).unwrap_or(true)) {
        return NONE;
    }
    // not rendered: an ancestor with `display: none` (10-27, found by the reflow test page)
    if let Some(st) = styles {
        let mut a = doc.node(n).parent;
        while a != NONE && a != od {
            if doc.element(a).is_some() && st.get(a).map(|s| s.display == crate::css::style::Display::None).unwrap_or(false) {
                return NONE;
            }
            a = doc.node(a).parent;
        }
    }
    let mut c = doc.node(n).parent;
    let mut k = 0;
    while c != NONE && c != body && k < 500 {
        if doc.element(c).is_some() {
            if pos(c) != crate::css::style::Position::Static || matches!(doc.tag(c), "td" | "th" | "table") {
                return c;
            }
        }
        c = doc.node(c).parent;
        k += 1;
    }
    if c == body { body } else { NONE }
}

/// (top, left) border widths of an element's box.
fn border_tl(vm: &mut Vm, n: NodeId) -> (f32, f32) {
    let h = host(vm);
    if h.styles.is_null() {
        return (0.0, 0.0);
    }
    unsafe { &*h.styles }.get(n).map(|s| (s.border(0), s.border(3))).unwrap_or((0.0, 0.0))
}

/// (client w, client h, scroll w, scroll h) of an element's box, from the last layout.
fn scroll_sizes(vm: &mut Vm, n: NodeId) -> Option<(f32, f32, f32, f32)> {
    fresh_layout(vm);
    layout_metrics(host(vm), n)
}

/// Scroll position of an element's own box (not the page).
fn elem_scroll(vm: &mut Vm, n: NodeId) -> (f32, f32) {
    let h = host(vm);
    let (x, y) = h.doc.scroll_of(n);
    if (x, y) == (0.0, 0.0) || h.layout.is_null() {
        return (x, y);
    }
    // the content may have shrunk since it was set
    match unsafe { &*h.layout }.scroller(n) {
        Some(s) => (if x > s.max.0 { s.max.0 } else { x }, if y > s.max.1 { s.max.1 } else { y }),
        None => (x, y),
    }
}

/// Scrolls an element's own box (`None` keeps that axis), clamped to what it can scroll.
/// The browser builds a new display list and fires `scroll` at the element afterwards.
fn set_elem_scroll(vm: &mut Vm, n: NodeId, x: Option<f32>, y: Option<f32>) {
    let Some((cw, ch, sw, sh)) = scroll_sizes(vm, n) else { return };
    let (ox, oy) = host(vm).doc.scroll_of(n);
    // the page changed after the last layout: the box may scroll more than that layout
    // knows (Facebook freezes its page in a box that has just become `overflow: auto` and
    // scrolls it to where the page was, in the same task). The position is kept; the
    // next display list and every read clamp it to the box's range.
    let stale = {
        let h = host(vm);
        !h.layout.is_null() && unsafe { &*h.layout }.doc_gen != h.doc.generation
    };
    let lim = |v: f32, max: f32| if v.is_nan() || v < 0.0 { 0.0 } else if v > max && !stale { max } else { v };
    let (mx, my) = (if sw - cw < 1.0 { 0.0 } else { sw - cw }, if sh - ch < 1.0 { 0.0 } else { sh - ch });
    let (nx, ny) = (lim(x.unwrap_or(ox), mx), lim(y.unwrap_or(oy), my));
    let h = host(vm);
    if h.doc.set_scroll(n, nx, ny) && !h.out.scrolled.contains(&n) {
        h.out.scrolled.push(n);
    }
}

/// `scrollTo(x, y)` / `scrollTo({ left, top })` arguments (None = not given).
fn scroll_args(vm: &mut Vm, a0: &Value, a1: &Value) -> JsResult<(Option<f32>, Option<f32>)> {
    let num = |vm: &mut Vm, v: Value| -> JsResult<Option<f32>> {
        if matches!(v, Value::Undefined | Value::Null) {
            return Ok(None);
        }
        let f = vm.to_number(&v)?;
        Ok(if f.is_nan() { None } else { Some(f as f32) })
    };
    if let Value::Object(o) = a0 {
        let (kl, kt) = (vm.key_str("left"), vm.key_str("top"));
        let l = vm.get(*o, kl)?;
        let t = vm.get(*o, kt)?;
        return Ok((num(vm, l)?, num(vm, t)?));
    }
    Ok((num(vm, a0.clone())?, num(vm, a1.clone())?))
}

fn text_of(h: &DomHost, n: NodeId) -> String {
    h.doc.text_content(n)
}

/// innerText approximation: text with <br>/block breaks.
fn inner_text(h: &DomHost, n: NodeId, out: &mut String) {
    for c in h.doc.children(n) {
        match &h.doc.node(c).data {
            NodeData::Text(t) => out.push_str(&collapse_ws_keep(t)),
            NodeData::Element(e) => {
                if matches!(e.name.as_str(), "script" | "style" | "template" | "head" | "noscript") {
                    continue;
                }
                if e.name == "br" {
                    out.push('\n');
                    continue;
                }
                let block = matches!(e.name.as_str(), "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" | "header" | "footer" | "ul" | "ol" | "table" | "pre" | "blockquote" | "form" | "nav" | "main");
                if block && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                inner_text(h, c, out);
                if block && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            _ => {}
        }
    }
}

fn collapse_ws_keep(s: &str) -> String {
    let mut out = String::new();
    let mut ws = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !ws {
                out.push(' ');
            }
            ws = true;
        } else {
            out.push(c);
            ws = false;
        }
    }
    out
}

pub fn parse_selectors(vm: &mut Vm, s: &str) -> JsResult<Vec<Selector>> {
    let toks = crate::css::tokenizer::tokenize(s);
    match selectors::parse_list(&toks, false) {
        Some(l) if !l.is_empty() => Ok(l),
        _ => {
            let p = vm.intr.syntax_error_proto;
            Err(vm.make_error(p, &format!("Failed to execute 'querySelector': '{}' is not a valid selector.", s)))
        }
    }
}

fn state(h: &DomHost) -> State {
    State { hover: NONE, focus: h.focus, active: NONE, target: NONE, scope: NONE }
}

pub fn matches_any(h: &DomHost, n: NodeId, sels: &[Selector]) -> bool {
    matches_scoped(h, n, sels, n)
}

fn matches_scoped(h: &DomHost, n: NodeId, sels: &[Selector], scope: NodeId) -> bool {
    let st = State { scope, ..state(h) };
    h.doc.node(n).is_element() && sels.iter().any(|s| selectors::matches(&h.doc, n, s, &st))
}

fn query(vm: &mut Vm, root: NodeId, sel: &str, first: bool) -> JsResult<Vec<NodeId>> {
    // fast paths: #id, .class, tag
    let s = sel.trim();
    let simple_ident = |x: &str| !x.is_empty() && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    let h = host(vm);
    if let Some(id) = s.strip_prefix('#') {
        if simple_ident(id) {
            let mut out = Vec::new();
            for d in h.doc.descendants(root) {
                if h.doc.element(d).map(|e| e.id == id).unwrap_or(false) {
                    out.push(d);
                    if first {
                        break;
                    }
                }
            }
            return Ok(out);
        }
    }
    if let Some(c) = s.strip_prefix('.') {
        if simple_ident(c) {
            let mut out = Vec::new();
            for d in h.doc.descendants(root) {
                if h.doc.element(d).map(|e| e.has_class(c)).unwrap_or(false) {
                    out.push(d);
                    if first {
                        break;
                    }
                }
            }
            return Ok(out);
        }
    }
    if simple_ident(s) {
        let t = s.to_ascii_lowercase();
        let mut out = Vec::new();
        for d in h.doc.descendants(root) {
            if h.doc.element(d).map(|e| e.name == t || e.name.eq_ignore_ascii_case(s)).unwrap_or(false) {
                out.push(d);
                if first {
                    break;
                }
            }
        }
        return Ok(out);
    }
    let sels = parse_selectors(vm, s)?;
    let h = host(vm);
    let st = State { scope: if h.doc.node(root).is_element() { root } else { NONE }, ..state(h) };
    let mut out = Vec::new();
    for d in h.doc.descendants(root) {
        if h.doc.node(d).is_element() && sels.iter().any(|x| selectors::matches(&h.doc, d, x, &st)) {
            out.push(d);
            if first {
                break;
            }
        }
    }
    Ok(out)
}

/// Converts append/prepend arguments (nodes or strings) into one node or fragment.
fn nodes_arg(vm: &mut Vm, args: &[Value]) -> JsResult<Vec<NodeId>> {
    let mut out = Vec::new();
    for a in args {
        match node_of(vm, a) {
            Some(n) => out.push(n),
            None => {
                let s = vm.to_rust_string(a)?;
                out.push(host(vm).doc.create_text(&s));
            }
        }
    }
    Ok(out)
}

/// Inserts `child` into `parent` before `before` (NONE = append); fragments insert
/// their children. Runs connected-node hooks.
pub fn insert(vm: &mut Vm, parent: NodeId, child: NodeId, before: NodeId) -> JsResult<()> {
    let h = host(vm);
    if h.doc.is_ancestor(child, parent) {
        let p = vm.intr.error_proto;
        return Err(vm.make_error(p, "HierarchyRequestError: The new child element contains the parent."));
    }
    let kids: Vec<NodeId> = if matches!(h.doc.node(child).data, NodeData::Fragment) { h.doc.children(child).collect() } else { alloc::vec![child] };
    for k in &kids {
        let h = host(vm);
        if *k == before {
            continue;
        }
        h.doc.insert_before(parent, *k, before);
    }
    let connected = host(vm).doc.is_connected(parent);
    mo_note(vm, 0, parent, None, &kids, &[]);
    if connected {
        for k in kids {
            after_connect(vm, k)?;
        }
    }
    Ok(())
}

/// A node (and its subtree) became connected: run scripts, load styles, custom elements.
fn after_connect(vm: &mut Vm, n: NodeId) -> JsResult<()> {
    let mut list = alloc::vec![n];
    {
        let h = host(vm);
        list.extend(h.doc.descendants(n));
    }
    for d in list {
        let (tag, has_src) = {
            let h = host(vm);
            match h.doc.element(d) {
                Some(e) => (e.name.clone(), e.has_attr("src")),
                None => continue,
            }
        };
        match tag.as_str() {
            "script" => {
                if has_src {
                    maybe_load_script(vm, d);
                } else {
                    run_inline_script(vm, d);
                }
            }
            "link" => {
                let h = host(vm);
                let rel = h.doc.attr(d, "rel").unwrap_or("").to_ascii_lowercase();
                let in_frame = crate::frames::frame_of(&h.doc, d);
                if in_frame != NONE {
                    // a frame document's sheets: the host loads them with the frame's
                    // (`frames::wanted_sheets`, the DOM changed) and fires `load` / `error` at
                    // the link when its sheet is done (`frames::take_sheet_events`)
                    if rel.split_ascii_whitespace().any(|r| r == "stylesheet") {
                        super::frame_diag(vm, in_frame, 8, "a script added a stylesheet <link> to the frame's document (the host loads it)");
                    }
                    continue;
                }
                if rel.split_ascii_whitespace().any(|r| r == "stylesheet") {
                    h.out.styles_changed = true;
                    if let Some(href) = h.doc.attr(d, "href") {
                        let url = crate::url::resolve(&h.base.clone(), href);
                        let id = h.next_req;
                        h.next_req += 1;
                        h.out.requests.push(NetRequest { id, method: String::from("GET"), url, headers: Vec::new(), body: None, kind: ReqKind::Style(d), from: String::new() });
                    }
                }
            }
            "style" => host(vm).out.styles_changed = true,
            "iframe" => {
                super::frame_diag(vm, d, 4, "an iframe joins the document");
                // an iframe has a document as soon as it is in the page (scripts read its
                // contentWindow / contentDocument right after appending it); a `src` page is
                // loaded by the host (`frames::take_loads`)
                let h = host(vm);
                let page_url = h.url.clone();
                crate::frames::attach_one(&mut h.doc, d, &page_url);
            }
            t if t.contains('-') => {
                let w = wrap(vm, d);
                Script::call_global(vm, "__connected", &[w]);
            }
            _ => {}
        }
    }
    Ok(())
}

fn is_js_type(t: Option<&str>) -> Option<bool> {
    // Some(false) classic, Some(true) module, None = not JavaScript
    match t.map(|x| x.trim().to_ascii_lowercase()) {
        None => Some(false),
        Some(t) if t.is_empty() || t.contains("javascript") || t.contains("ecmascript") || t == "text/jscript" => Some(false),
        Some(t) if t == "module" => Some(true),
        _ => None,
    }
}

/// A `<script>` that is not in this realm's own document (a frame's: the frame's own realm
/// runs the scripts of its page, `script::realms`; one a script adds to another document is
/// not run - it would run in this realm, as this page). One FRAME line per frame.
fn in_frame_script(vm: &mut Vm, n: NodeId) -> bool {
    let h = host(vm);
    let root = h.my_root();
    let top = h.doc.top_of(n);
    if top == root || !matches!(h.doc.node(top).data, NodeData::Document) {
        return false;
    }
    let f = crate::frames::frame_of(&h.doc, n);
    if f != NONE {
        super::frame_diag(vm, f, 7, "a <script> added to another document by a script is not run");
    }
    true
}

fn maybe_load_script(vm: &mut Vm, n: NodeId) {
    let h = host(vm);
    if h.ran_scripts.contains(&n) || !h.doc.is_connected(n) {
        return;
    }
    if in_frame_script(vm, n) {
        return;
    }
    let h = host(vm);
    let Some(is_module) = is_js_type(h.doc.attr(n, "type")) else { return };
    let Some(src) = h.doc.attr(n, "src") else { return };
    if src.trim().is_empty() {
        return;
    }
    let url = crate::url::resolve(&crate::frames::base_of(&h.doc, n, &h.base), src.trim());
    h.ran_scripts.push(n);
    if is_module {
        super::modules::entry(vm, &url, n);
        return;
    }
    let h = host(vm);
    let id = h.next_req;
    h.next_req += 1;
    h.out.requests.push(NetRequest { id, method: String::from("GET"), url, headers: Vec::new(), body: None, kind: ReqKind::Script(n), from: String::new() });
}

fn run_inline_script(vm: &mut Vm, n: NodeId) {
    let h = host(vm);
    if h.ran_scripts.contains(&n) {
        return;
    }
    if in_frame_script(vm, n) {
        return;
    }
    let h = host(vm);
    let Some(is_module) = is_js_type(h.doc.attr(n, "type")) else { return };
    let src = h.doc.text_content(n);
    if src.trim().is_empty() {
        return;
    }
    h.ran_scripts.push(n);
    if is_module {
        super::modules::inline(vm, &src, n);
        return;
    }
    let h = host(vm);
    let prev = h.current_script;
    h.current_script = n;
    // nested run: errors are reported, not propagated
    let steps = vm.steps;
    if let Err(e) = vm.eval_script(&src, "inline") {
        let m = vm.error_to_string(&e);
        host(vm).out.console.push((3, m));
    }
    vm.restore_steps(steps);
    host(vm).current_script = prev;
}

fn remove_node(vm: &mut Vm, n: NodeId) {
    let parent = host(vm).doc.node(n).parent;
    host(vm).doc.detach(n);
    if parent != NONE {
        mo_note(vm, 0, parent, None, &[], &[n]);
    }
    let is_custom = host(vm).doc.tag(n).contains('-');
    if is_custom {
        let w = wrap(vm, n);
        Script::call_global(vm, "__disconnected", &[w]);
    }
}

fn set_inner_html(vm: &mut Vm, n: NodeId, html: &str) -> JsResult<()> {
    let h = host(vm);
    let kids: Vec<NodeId> = h.doc.children(n).collect();
    for k in kids {
        h.doc.detach(k);
    }
    let target = if h.doc.is_tag(n, "template") { template_content(h, n) } else { n };
    crate::html::parse_fragment(&mut host(vm).doc, target, html);
    host(vm).doc.touch(5, n);
    let connected = host(vm).doc.is_connected(n);
    mo_note(vm, 0, n, None, &[], &[]);
    if connected {
        let kids: Vec<NodeId> = host(vm).doc.children(n).collect();
        for k in kids {
            after_connect(vm, k)?;
        }
    }
    Ok(())
}

/// Template content lives in a fragment child we attach lazily (hidden from children).
fn template_content(h: &mut DomHost, n: NodeId) -> NodeId {
    // we keep template content as the element's own children (not rendered: templates
    // are display:none in the UA sheet)
    let _ = h;
    n
}

pub fn node_type(h: &DomHost, n: NodeId) -> u32 {
    match &h.doc.node(n).data {
        NodeData::Element(_) => 1,
        NodeData::Text(_) => 3,
        NodeData::Comment(_) => 8,
        NodeData::Document => 9,
        NodeData::Doctype(_) => 10,
        NodeData::Fragment => 11,
    }
}

fn form_of(h: &DomHost, n: NodeId) -> NodeId {
    if let Some(fid) = h.doc.attr(n, "form") {
        let f = h.doc.get_element_by_id_in(h.doc.owner_doc(n), fid);
        if f != NONE {
            return f;
        }
    }
    let mut c = h.doc.node(n).parent;
    while c != NONE {
        if h.doc.is_tag(c, "form") {
            return c;
        }
        c = h.doc.node(c).parent;
    }
    NONE
}

pub fn element_value(h: &DomHost, n: NodeId) -> String {
    let Some(e) = h.doc.element(n) else { return String::new() };
    match e.name.as_str() {
        "textarea" => e.value.clone().unwrap_or_else(|| h.doc.text_content(n)),
        "select" => {
            if let Some(v) = &e.value {
                return v.clone();
            }
            let mut first = None;
            for o in h.doc.descendants(n) {
                if h.doc.is_tag(o, "option") {
                    let v = option_value(h, o);
                    if first.is_none() {
                        first = Some(v.clone());
                    }
                    if h.doc.attr(o, "selected").is_some() {
                        return v;
                    }
                }
            }
            first.unwrap_or_default()
        }
        "option" => option_value(h, n),
        _ => {
            let ty = e.attr("type").unwrap_or("").to_ascii_lowercase();
            e.value.clone().unwrap_or_else(|| String::from(e.attr("value").unwrap_or(if ty == "checkbox" || ty == "radio" { "on" } else { "" })))
        }
    }
}

fn option_value(h: &DomHost, o: NodeId) -> String {
    h.doc.attr(o, "value").map(String::from).unwrap_or_else(|| collapse_ws(&h.doc.text_content(o)))
}

fn options_of(h: &DomHost, sel: NodeId) -> Vec<NodeId> {
    h.doc.descendants(sel).filter(|&d| h.doc.is_tag(d, "option")).collect()
}

// ---------------------------------------------------------------- MutationObserver (J1.2)

/// A DOM change for the MutationObservers (web-speed-3 J1.2; kind 0 childList, 1 attributes,
/// 2 characterData): matched against the registrations here, a record for each observer
/// with a matching one (one per observer, like the prelude's `__mutation` before), and the
/// prelude asked once for a delivery microtask.
fn mo_note(vm: &mut Vm, kind: u8, target: NodeId, attr: Option<&str>, added: &[NodeId], removed: &[NodeId]) {
    let h = host(vm);
    if h.mo.regs.is_empty() {
        return;
    }
    let need = [MO_CHILD, MO_ATTR, MO_CDATA][kind.min(2) as usize];
    let mut hits: Vec<u32> = Vec::new();
    for r in &h.mo.regs {
        if r.flags & need == 0 || hits.contains(&r.mo) {
            continue;
        }
        if kind == 1 {
            if let Some(f) = &r.filter {
                if !attr.map(|a| f.iter().any(|x| x == a)).unwrap_or(false) {
                    continue;
                }
            }
        }
        if r.target == target || (r.flags & MO_SUBTREE != 0 && h.doc.is_ancestor(r.target, target)) {
            hits.push(r.mo);
        }
    }
    if hits.is_empty() {
        return;
    }
    for mo in hits {
        h.mo.pending.entry(mo).or_default().push(MoRec { kind, target, attr: attr.map(String::from), added: added.to_vec(), removed: removed.to_vec() });
    }
    if !h.mo.queued {
        h.mo.queued = true;
        Script::call_global(vm, "__moQueue", &[]);
    }
}

/// `__moNew()`: the id of a new MutationObserver.
pub fn mo_new(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let h = host(vm);
    h.mo.next = h.mo.next.wrapping_add(1).max(1);
    Ok(Value::Number(h.mo.next as f64))
}

/// `__moObserve(id, target, flags, attributeFilter | null)`: observing the same target again
/// replaces its options.
pub fn mo_observe(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let id = num_of(&arg(a, 0)) as u32;
    let Some(target) = node_of(vm, &arg(a, 1)) else { return Ok(Value::Undefined) };
    let flags = num_of(&arg(a, 2)) as u8;
    let filter = match arg(a, 3) {
        Value::Null | Value::Undefined => None,
        f => {
            let mut v = Vec::new();
            for x in array_items(vm, &f) {
                v.push(vm.to_rust_string(&x)?);
            }
            Some(v)
        }
    };
    let h = host(vm);
    h.mo.regs.retain(|r| !(r.mo == id && r.target == target));
    h.mo.regs.push(MoReg { mo: id, target, flags, filter });
    Ok(Value::Undefined)
}

/// `__moDisconnect(id)`: its registrations and pending records go.
pub fn mo_disconnect(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let id = num_of(&arg(a, 0)) as u32;
    let h = host(vm);
    h.mo.regs.retain(|r| r.mo != id);
    h.mo.pending.remove(&id);
    Ok(Value::Undefined)
}

/// `__moDone()`: the delivery microtask runs (a change in a callback asks for the next one).
pub fn mo_done(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    host(vm).mo.queued = false;
    Ok(Value::Undefined)
}

/// `__moTake(id)`: the observer's pending records as MutationRecord-like objects (what the
/// prelude made before: added / removed nodes a NodeList, `[]` when none).
pub fn mo_take(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let id = num_of(&arg(a, 0)) as u32;
    let recs = host(vm).mo.pending.remove(&id).unwrap_or_default();
    let mut out = Vec::with_capacity(recs.len());
    for r in recs {
        let o = vm.new_object();
        let ty = Value::str(["childList", "attributes", "characterData"][r.kind.min(2) as usize]);
        let target = wrap(vm, r.target);
        let attr = match &r.attr {
            Some(n) => Value::string(n.clone()),
            None => Value::Null,
        };
        let added = if r.added.is_empty() { Value::Object(vm.new_array(Vec::new())) } else { node_list(vm, r.added) };
        let removed = if r.removed.is_empty() { Value::Object(vm.new_array(Vec::new())) } else { node_list(vm, r.removed) };
        for (k, v) in [("type", ty), ("target", target), ("attributeName", attr), ("attributeNamespace", Value::Null), ("addedNodes", added), ("removedNodes", removed), ("previousSibling", Value::Null), ("nextSibling", Value::Null), ("oldValue", Value::Null)] {
            let key = vm.key_str(k);
            vm.define_data(o, key, v, DEFAULT_FLAGS);
        }
        out.push(Value::Object(o));
    }
    Ok(Value::Object(vm.new_array(out)))
}

// ---------------------------------------------------------------- IntersectionObserver (J1.1)

/// Items of a JS array (empty for anything else).
fn array_items(vm: &Vm, v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => match &vm.obj(*o).kind {
            smiley_js::object::ObjKind::Array(a) => a.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn num_of(v: &Value) -> f64 {
    match v {
        Value::Number(n) => *n,
        _ => 0.0,
    }
}

/// `__ioNew()`: the id of a new IntersectionObserver (its state is `DomHost::io_state`).
pub fn io_new(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let h = host(vm);
    let id = h.io_next;
    h.io_next = h.io_next.wrapping_add(1).max(1);
    Ok(Value::Number(id as f64))
}

/// `__ioForget(id, el)`: the observer stops watching `el`; without an element (`disconnect`),
/// all of its elements.
pub fn io_forget(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let id = num_of(&arg(a, 0)) as u32;
    let el = node_of(vm, &arg(a, 1));
    let h = host(vm);
    match el {
        Some(n) => {
            h.io_state.remove(&(id, n));
        }
        None => {
            let keys: Vec<(u32, NodeId)> = h.io_state.range((id, 0)..=(id, NONE)).map(|(k, _)| *k).collect();
            for k in keys {
                h.io_state.remove(&k);
            }
        }
    }
    Ok(Value::Undefined)
}

/// `__ioPass(id, els, left, top, right, bottom, thresholds)` (web-speed-3 J1.1): the
/// prelude's IntersectionObserver check of one observer, in Rust: every element's rectangle as
/// `getBoundingClientRect` gives it (through the rect index, L1.1), its intersection with the
/// root rectangle (already grown by `rootMargin`), the state per (observer, element). Answers
/// `[elements in the document without a box, [el, isIntersecting, ratio, its DOMRect, x0, y0,
/// x1, y1] ...]`: an entry only where the state changed (the first check of an element always
/// gives one) - the same entries the JS loop made.
pub fn io_pass(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let id = num_of(&arg(a, 0)) as u32;
    let els = array_items(vm, &arg(a, 1));
    let (r0, r1, r2, r3) = (num_of(&arg(a, 2)), num_of(&arg(a, 3)), num_of(&arg(a, 4)), num_of(&arg(a, 5)));
    let ths: Vec<f64> = array_items(vm, &arg(a, 6)).iter().map(num_of).collect();
    let mut out: Vec<Value> = alloc::vec![Value::Number(0.0)];
    let mut no_box = 0u32;
    for v in els {
        let Some(n) = node_of(vm, &v) else { continue };
        let connected = host(vm).doc.is_connected(n);
        // as getBoundingClientRect: viewport coordinates unless under a fixed box, a DOMRect
        // of f32 sums made f64
        let r = rect(vm, n);
        let (sx, sy) = host(vm).scroll;
        let fixed = is_fixed_ancestor(vm, n);
        let (x, y, w, hh) = r.unwrap_or((0.0, 0.0, 0.0, 0.0));
        let (x, y) = if fixed { (x, y) } else { (x - sx, y - sy) };
        let (left, top, right, bottom, width, height) = (x as f64, y as f64, (x + w) as f64, (y + hh) as f64, w as f64, hh as f64);
        let boxed = width > 0.0 || height > 0.0;
        if !boxed && connected {
            no_box += 1;
        }
        // edge-adjacent counts (a 0-high marker at the root's edge intersects); no box does not
        let (x0, y0, x1, y1) = (left.max(r0), top.max(r1), right.min(r2), bottom.min(r3));
        let inter = boxed && connected && x0 <= x1 && y0 <= y1;
        let area = width * height;
        let ratio = if !inter {
            0.0
        } else if area > 0.0 {
            (((x1 - x0) * (y1 - y0)) / area).min(1.0)
        } else {
            1.0
        };
        let mut ti = 0usize;
        while ti < ths.len() && ths[ti] <= ratio {
            ti += 1;
        }
        let st = if inter { 1000 + ti as u16 } else { ti as u16 };
        let h = host(vm);
        if h.io_state.get(&(id, n)) == Some(&st) {
            continue;
        }
        h.io_state.insert((id, n), st);
        let rv = dom_rect(vm, x, y, w, hh);
        let e = vm.new_array(alloc::vec![v, Value::Bool(inter), Value::Number(ratio), rv, Value::Number(x0), Value::Number(y0), Value::Number(x1), Value::Number(y1)]);
        out.push(Value::Object(e));
    }
    out[0] = Value::Number(no_box as f64);
    Ok(Value::Object(vm.new_array(out)))
}

fn dom_rect(vm: &mut Vm, x: f32, y: f32, w: f32, hgt: f32) -> Value {
    let o = vm.new_object();
    let proto = vm.get(vm.global, vm.atoms.lookup("DOMRect").map(PropKey::Atom).unwrap_or(PropKey::Atom(smiley_js::atoms::a::EMPTY)));
    if let Ok(Value::Object(c)) = proto {
        if let Ok(Value::Object(p)) = vm.get(c, PropKey::Atom(smiley_js::atoms::a::PROTOTYPE)) {
            vm.obj_mut(o).proto = Some(p);
        }
    }
    for (k, v) in [("x", x), ("y", y), ("width", w), ("height", hgt), ("top", y), ("left", x), ("right", x + w), ("bottom", y + hgt)] {
        let key = vm.key_str(k);
        vm.define_data(o, key, Value::Number(v as f64), DEFAULT_FLAGS);
    }
    Value::Object(o)
}

// ---------------------------------------------------------------- properties

/// HYDRDIAG (temporary): remember a DOM walk step (React hydration walks with these).
fn walk_note(vm: &mut Vm, from: NodeId, to: NodeId, kind: u8) {
    let h = host(vm);
    let i = h.walk_i;
    h.walk[i] = (from, to, kind);
    h.walk_i = (i + 1) % 16;
}

fn prop_get(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let n = this_node(vm, info)?;
    let d = info.data;
    match d {
        82 => {
            super::frame_diag(vm, n, 1, "a script reads iframe.contentWindow");
            return Ok(frame_window(vm, n));
        }
        140 => {
            super::frame_diag(vm, n, 6, "a script reads iframe.contentDocument");
            return Ok(frame_document(vm, n));
        }
        _ => {}
    }
    let h = host(vm);
    let doc = &h.doc;
    let node = doc.node(n);
    // this realm's document (the page's, or a frame realm's own)
    let my_root = h.my_root();
    let v = match d {
        0 => Value::Number(node_type(h, n) as f64),
        1 => Value::string(match &node.data {
            NodeData::Element(e) => {
                if e.foreign {
                    e.name.clone()
                } else {
                    e.name.to_ascii_uppercase()
                }
            }
            NodeData::Text(_) => String::from("#text"),
            NodeData::Comment(_) => String::from("#comment"),
            NodeData::Document => String::from("#document"),
            NodeData::Fragment => String::from("#document-fragment"),
            NodeData::Doctype(t) => String::from(t.split_ascii_whitespace().next().unwrap_or("html")),
        }),
        2 | 130 => match &node.data {
            NodeData::Text(t) | NodeData::Comment(t) => Value::string(t.clone()),
            _ => Value::Null,
        },
        3 => match &node.data {
            NodeData::Document | NodeData::Doctype(_) => Value::Null,
            _ => Value::string(text_of(h, n)),
        },
        4 => {
            let p = node.parent;
            return Ok(wrap(vm, p));
        }
        5 => {
            let p = doc.parent_element(n);
            return Ok(wrap(vm, p));
        }
        6 => {
            let kids: Vec<NodeId> = doc.children(n).collect();
            return Ok(node_list(vm, kids));
        }
        7 => {
            let c = node.first_child;
            walk_note(vm, n, c, 7);
            return Ok(wrap(vm, c));
        }
        8 => {
            let c = node.last_child;
            return Ok(wrap(vm, c));
        }
        9 => {
            let c = node.prev;
            return Ok(wrap(vm, c));
        }
        10 => {
            let c = node.next;
            walk_note(vm, n, c, 10);
            return Ok(wrap(vm, c));
        }
        11 => {
            if matches!(node.data, NodeData::Document) {
                Value::Null
            } else {
                // the document the node is in (a frame's), the realm's own for a detached node
                let r = doc.owner_doc(n);
                let r = if r == doc.root && h.realm != 0 && !matches!(doc.node(doc.top_of(n)).data, NodeData::Document) { my_root } else { r };
                return Ok(wrap(vm, r));
            }
        }
        12 => Value::Bool(doc.is_connected(n)),
        13 => Value::string(crate::frames::base_of(doc, n, &h.base)),
        20 => Value::string(doc.element(n).map(|e| if e.foreign { e.name.clone() } else { e.name.to_ascii_uppercase() }).unwrap_or_default()),
        21 => Value::string(doc.element(n).map(|e| e.id.clone()).unwrap_or_default()),
        22 => Value::string(String::from(doc.attr(n, "class").unwrap_or(""))),
        23 => return Ok(super::style::sub_object(vm, n, T_CLASSLIST)),
        24 => {
            let attrs: Vec<(String, String)> = doc.element(n).map(|e| e.attrs.clone()).unwrap_or_default();
            let mut items = Vec::new();
            for (k, v) in attrs {
                let o = vm.new_object();
                let kn = vm.key_str("name");
                let kv = vm.key_str("value");
                let kl = vm.key_str("localName");
                vm.define_data(o, kn, Value::string(k.clone()), DEFAULT_FLAGS);
                vm.define_data(o, kl, Value::string(k.clone()), DEFAULT_FLAGS);
                vm.define_data(o, kv, Value::string(v), DEFAULT_FLAGS);
                let key = vm.key_str(&k);
                items.push((key, o));
            }
            let arr = vm.new_array(items.iter().map(|x| Value::Object(x.1)).collect());
            for (k, o) in items {
                if !matches!(k, PropKey::Index(_)) {
                    vm.define_data(arr, k, Value::Object(o), 0);
                }
            }
            let gni = vm.key_str("getNamedItem");
            let f = vm.new_native("getNamedItem", 1, list_item, 1, false);
            vm.define_data(arr, gni, Value::Object(f), 0);
            return Ok(Value::Object(arr));
        }
        25 => Value::string(doc.inner_html(n)),
        26 => Value::string(doc.outer_html(n)),
        27 => {
            let mut s = String::new();
            inner_text(h, n, &mut s);
            Value::string(String::from(s.trim_end_matches('\n')))
        }
        28 => {
            let kids: Vec<NodeId> = doc.element_children(n).collect();
            return Ok(node_list(vm, kids));
        }
        29 => Value::Number(doc.element_children(n).count() as f64),
        30 => {
            let c = doc.element_children(n).next().unwrap_or(NONE);
            return Ok(wrap(vm, c));
        }
        31 => {
            let c = doc.element_children(n).last().unwrap_or(NONE);
            return Ok(wrap(vm, c));
        }
        32 => {
            let c = doc.prev_element(n);
            return Ok(wrap(vm, c));
        }
        33 => {
            let c = doc.next_element(n);
            return Ok(wrap(vm, c));
        }
        34 => return Ok(super::style::sub_object(vm, n, T_STYLE)),
        35 => return Ok(super::style::sub_object(vm, n, T_DATASET)),
        36 | 37 | 38 | 39 | 43 | 44 => {
            let (de, bd) = (doc.doc_element_of(my_root), doc.body_of(my_root));
            let is_root = n == de || n == bd;
            let vp = h.viewport;
            let full_h = if h.layout.is_null() { vp.1 } else { unsafe { (*h.layout).height } };
            if is_root && (d == 36 || d == 37) && n == de {
                return Ok(Value::Number(if d == 36 { vp.0 as f64 } else { vp.1 as f64 }));
            }
            if !is_root && (d == 43 || d == 44) {
                // what the box can scroll (never less than what it shows)
                if let Some((_, _, sw, sh)) = scroll_sizes(vm, n) {
                    return Ok(Value::Number(libm_round(if d == 43 { sw } else { sh }) as f64));
                }
            }
            let r = rect(vm, n);
            let (w, hh) = r.map(|r| (r.2, r.3)).unwrap_or((0.0, 0.0));
            let v = match d {
                36 | 38 | 43 => w,
                44 if is_root => {
                    if full_h > hh {
                        full_h
                    } else {
                        hh
                    }
                }
                _ => hh,
            };
            Value::Number(libm_round(v) as f64)
        }
        40 | 41 => {
            // relative to the offsetParent's padding edge
            let r = rect(vm, n);
            let p = offset_parent(vm, n);
            let pr = if p == NONE { None } else { rect(vm, p) };
            let (bt, bl) = if p == NONE { (0.0, 0.0) } else { border_tl(vm, p) };
            let v = r.map(|r| if d == 40 { r.1 - pr.map(|p| p.1 + bt).unwrap_or(0.0) } else { r.0 - pr.map(|p| p.0 + bl).unwrap_or(0.0) }).unwrap_or(0.0);
            Value::Number(libm_round(v) as f64)
        }
        42 => {
            let p = offset_parent(vm, n);
            if p == NONE {
                Value::Null
            } else {
                return Ok(wrap(vm, p));
            }
        }
        45 | 46 => {
            let is_root = n == doc.doc_element_of(my_root) || n == doc.body_of(my_root);
            if is_root {
                Value::Number(if d == 45 { h.scroll.1 as f64 } else { 0.0 })
            } else {
                let (x, y) = elem_scroll(vm, n);
                Value::Number(libm_round(if d == 45 { y } else { x }) as f64)
            }
        }
        47 => Value::Bool(doc.attr(n, "hidden").is_some()),
        48 => Value::string(doc.element(n).map(|e| e.name.clone()).unwrap_or_default()),
        49 => Value::str(if doc.element(n).map(|e| e.foreign).unwrap_or(false) { "http://www.w3.org/2000/svg" } else { "http://www.w3.org/1999/xhtml" }),
        50 => {
            if doc.attr(n, "data-shadow-root").is_some() {
                return Ok(wrap(vm, n));
            }
            Value::Null
        }
        51 | 52 => Value::Number(0.0),
        53 => Value::string(String::from(doc.attr(n, "slot").unwrap_or(""))),
        54 => return Ok(wrap(vm, n)),
        55 => Value::str("open"),
        60 => Value::string(element_value(h, n)),
        61 => Value::Bool(doc.element(n).map(|e| e.checked.unwrap_or_else(|| e.has_attr("checked"))).unwrap_or(false)),
        62 => {
            // option.selected
            let mut sel = doc.node(n).parent;
            while sel != NONE && !doc.is_tag(sel, "select") {
                sel = doc.node(sel).parent;
            }
            if sel == NONE {
                Value::Bool(doc.attr(n, "selected").is_some())
            } else {
                Value::Bool(element_value(h, sel) == option_value(h, n))
            }
        }
        63 => {
            let v = element_value(h, n);
            let opts = options_of(h, n);
            Value::Number(opts.iter().position(|&o| option_value(h, o) == v).map(|i| i as f64).unwrap_or(-1.0))
        }
        64 => {
            let opts = options_of(h, n);
            return Ok(node_list(vm, opts));
        }
        65 => {
            let f = form_of(h, n);
            return Ok(wrap(vm, f));
        }
        66 => {
            let fields: Vec<NodeId> = doc.descendants(n).filter(|&x| matches!(doc.tag(x), "input" | "select" | "textarea" | "button" | "fieldset" | "output")).collect();
            let list = node_list(vm, fields.clone());
            // named access form.elements.email
            if let Value::Object(lo) = &list {
                for f in fields {
                    let nm = host(vm).doc.attr(f, "name").map(String::from);
                    if let Some(nm) = nm {
                        if !nm.is_empty() {
                            let k = vm.key_str(&nm);
                            let w = wrap(vm, f);
                            vm.define_data(*lo, k, w, 0);
                        }
                    }
                }
            }
            return Ok(list);
        }
        67 => {
            let c = if doc.is_tag(n, "select") { options_of(h, n).len() } else { doc.descendants(n).filter(|&x| matches!(doc.tag(x), "input" | "select" | "textarea" | "button")).count() };
            Value::Number(c as f64)
        }
        68 => Value::string(if doc.is_tag(n, "textarea") { doc.text_content(n) } else { String::from(doc.attr(n, "value").unwrap_or("")) }),
        69 => Value::Bool(doc.attr(n, "checked").is_some()),
        71 => {
            // template.content: a fragment holding the template's children
            let key_cache = doc.attr(n, "data-content-frag").and_then(|x| x.parse::<u32>().ok());
            if let Some(f) = key_cache {
                return Ok(wrap(vm, f));
            }
            let h = host(vm);
            let frag = h.doc.create_fragment();
            let kids: Vec<NodeId> = h.doc.children(n).collect();
            for k in kids {
                h.doc.append_child(frag, k);
            }
            h.doc.element_mut(n).unwrap().set_attr("data-content-frag", &format!("{}", frag));
            return Ok(wrap(vm, frag));
        }
        72 => Value::string(collapse_ws(&doc.text_content(n))),
        73 | 74 => {
            let r = rect(vm, n);
            Value::Number(r.map(|r| if d == 73 { r.2 } else { r.3 } as f64).unwrap_or(0.0))
        }
        75 => Value::Bool(true),
        76 => {
            let base = crate::frames::base_of(doc, n, &h.base);
            Value::string(doc.attr(n, "src").map(|s| crate::url::resolve(&base, s)).unwrap_or_default())
        }
        78 => {
            let o = vm.new_object();
            for (k, v) in [("valid", true), ("valueMissing", false), ("typeMismatch", false), ("patternMismatch", false), ("tooLong", false), ("tooShort", false), ("rangeUnderflow", false), ("rangeOverflow", false), ("stepMismatch", false), ("badInput", false), ("customError", false)] {
                let key = vm.key_str(k);
                vm.define_data(o, key, Value::Bool(v), DEFAULT_FLAGS);
            }
            return Ok(Value::Object(o));
        }
        79 | 84 | 85 | 86 | 87 | 129 => return Ok(node_list(vm, Vec::new())),
        80 => Value::Number(element_value(h, n).chars().count() as f64),
        81 | 122 => Value::Null,
        83 => Value::Bool(doc.attr(n, "contenteditable").map(|v| v != "false").unwrap_or(false)),
        88 => Value::Number(crate::css::values::fmax(0.0, 0.0) as f64 + element_value(h, n).trim().parse::<f64>().unwrap_or(f64::NAN)),
        89 => Value::Bool(false),
        90 => Value::Bool(true),
        91 => Value::Number(0.0),
        92 | 93 => Value::Number(0.0),
        94 => Value::Number(1.0),
        95 => Value::Bool(doc.attr(n, "muted").is_some()),
        96 => Value::Number(0.0),
        97 => Value::str(""),
        98 => Value::Bool(true),
        // ---- Document (`n` is the page's document or a frame's)
        100 => {
            let e = doc.doc_element_of(n);
            return Ok(wrap(vm, e));
        }
        101 => {
            let e = doc.head_of(n);
            return Ok(wrap(vm, e));
        }
        102 => {
            let e = doc.body_of(n);
            return Ok(wrap(vm, e));
        }
        103 => Value::string(doc.title_of(n)),
        104 => {
            if n == my_root {
                Value::str(h.ready_state)
            } else {
                // a frame document is parsed at once; `document.open()` makes it "loading"
                let owner = doc.frame_owner(n);
                let writing = doc.frames.get(&owner).map(|f| f.writing.is_some()).unwrap_or(false);
                Value::str(if writing { "loading" } else { "complete" })
            }
        }
        105 => {
            let s: Vec<String> = h.cookies.iter().map(|(k, v)| format!("{}={}", k, v)).collect();
            Value::string(s.join("; "))
        }
        106 => {
            if n == my_root {
                Value::string(h.url.clone())
            } else {
                Value::string(crate::frames::doc_url(doc, n, &h.url))
            }
        }
        107 => {
            let owner = doc.frame_owner(n);
            Value::string(doc.frames.get(&owner).map(|f| f.referrer.clone()).unwrap_or_default())
        }
        108 => {
            if n == my_root {
                Value::string(url_part(&h.url, "hostname"))
            } else {
                Value::string(url_part(&crate::frames::base_of_doc(doc, n, &h.base), "hostname"))
            }
        }
        109 => {
            if n == my_root {
                Value::Object(vm.global)
            } else {
                // a frame document's window; a document that is no frame's has none
                let owner = doc.frame_owner(n);
                if owner == NONE {
                    Value::Null
                } else {
                    return Ok(frame_window(vm, owner));
                }
            }
        }
        110 => {
            // the focused element of this document; focus inside one of its frames: that
            // frame's iframe; none: the body
            let focus = h.focus;
            let mut f = NONE;
            if focus != NONE && doc.is_connected(focus) {
                if doc.top_of(focus) == n {
                    f = focus;
                } else {
                    let mut fr = crate::frames::frame_of(doc, focus);
                    while fr != NONE && doc.top_of(fr) != n {
                        fr = crate::frames::frame_of(doc, fr);
                    }
                    f = fr;
                }
            }
            if f == NONE {
                f = doc.body_of(n);
            }
            return Ok(wrap(vm, f));
        }
        111 | 112 | 113 | 114 => {
            let tag = match d {
                111 => "form",
                112 => "img",
                113 => "a",
                _ => "script",
            };
            let list: Vec<NodeId> = doc.descendants(n).filter(|&x| doc.is_tag(x, tag) && (d != 113 || doc.attr(x, "href").is_some())).collect();
            return Ok(node_list(vm, list));
        }
        115 => Value::str("visible"),
        116 => Value::Bool(false),
        117 => Value::str("UTF-8"),
        118 => Value::str(if doc.quirks { "BackCompat" } else { "CSS1Compat" }),
        119 => {
            let c = h.current_script;
            return Ok(wrap(vm, c));
        }
        121 => {
            let dt = doc.children(n).find(|&c| matches!(doc.node(c).data, NodeData::Doctype(_))).unwrap_or(NONE);
            return Ok(wrap(vm, dt));
        }
        123 => {
            let e = doc.doc_element_of(n);
            return Ok(wrap(vm, e));
        }
        125 => Value::str("01/01/2026 00:00:00"),
        126 => Value::string(String::from(doc.attr(doc.doc_element_of(n), "dir").unwrap_or(""))),
        127 => Value::str("off"),
        128 => Value::str("text/html"),
        131 => Value::Number(match &node.data {
            NodeData::Text(t) | NodeData::Comment(t) => smiley_js::JsStr::new(t).len() as f64,
            _ => 0.0,
        }),
        132 => Value::string(text_of(h, n)),
        _ => Value::Undefined,
    };
    Ok(v)
}

fn libm_round(v: f32) -> f32 {
    let f = v as f64;
    let r = if f >= 0.0 { (f + 0.5) as i64 as f64 } else { -((-f + 0.5) as i64 as f64) };
    r as f32
}

fn prop_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = this_node(vm, info)?;
    let v = arg(args, 0);
    match info.data {
        2 | 130 => {
            let s = if v.is_nullish() { String::new() } else { vm.to_rust_string(&v)? };
            host(vm).doc.set_text(n, &s);
            mo_note(vm, 2, n, None, &[], &[]);
        }
        3 | 27 => {
            let s = if v.is_nullish() { String::new() } else { vm.to_rust_string(&v)? };
            let is_el = host(vm).doc.node(n).is_element() || matches!(host(vm).doc.node(n).data, NodeData::Fragment);
            if is_el {
                let kids: Vec<NodeId> = host(vm).doc.children(n).collect();
                for k in kids {
                    host(vm).doc.detach(k);
                }
                if !s.is_empty() {
                    if info.data == 27 && s.contains('\n') {
                        for (i, line) in s.split('\n').enumerate() {
                            let h = host(vm);
                            if i > 0 {
                                let br = h.doc.create_element("br");
                                h.doc.append_child(n, br);
                            }
                            let t = h.doc.create_text(line);
                            h.doc.append_child(n, t);
                        }
                    } else {
                        let h = host(vm);
                        let t = h.doc.create_text(&s);
                        h.doc.append_child(n, t);
                    }
                }
                let tag = String::from(host(vm).doc.tag(n));
                if tag == "style" {
                    host(vm).out.styles_changed = true;
                } else if tag == "script" && host(vm).doc.is_connected(n) {
                    run_inline_script(vm, n);
                }
                mo_note(vm, 0, n, None, &[], &[]);
            } else {
                host(vm).doc.set_text(n, &s);
            }
        }
        21 => {
            let s = vm.to_rust_string(&v)?;
            set_attr(vm, n, "id", &s);
        }
        22 => {
            let s = vm.to_rust_string(&v)?;
            set_attr(vm, n, "class", &s);
        }
        25 => {
            let s = if v.is_nullish() { String::new() } else { vm.to_rust_string(&v)? };
            set_inner_html(vm, n, &s)?;
            if host(vm).doc.is_tag(n, "style") {
                host(vm).out.styles_changed = true;
            }
        }
        26 => {
            let s = vm.to_rust_string(&v)?;
            let h = host(vm);
            let parent = h.doc.node(n).parent;
            if parent != NONE {
                let frag = h.doc.create_fragment();
                crate::html::parse_fragment(&mut host(vm).doc, frag, &s);
                let next = host(vm).doc.node(n).next;
                host(vm).doc.detach(n);
                insert(vm, parent, frag, next)?;
            }
        }
        34 => {
            let s = vm.to_rust_string(&v)?;
            set_attr(vm, n, "style", &s);
        }
        45 | 46 => {
            let d = info.data;
            let v = vm.to_number(&v)? as f32;
            let h = host(vm);
            let root = h.my_root();
            if n == h.doc.doc_element_of(root) || n == h.doc.body_of(root) {
                if d == 45 {
                    h.out.scroll_to = Some((0.0, v));
                }
            } else if d == 45 {
                set_elem_scroll(vm, n, None, Some(v));
            } else {
                set_elem_scroll(vm, n, Some(v), None);
            }
        }
        80 | 88 | 89 | 92 | 94 | 95 => {}
        47 => {
            if v.truthy() {
                set_attr(vm, n, "hidden", "");
            } else {
                remove_attr(vm, n, "hidden");
            }
        }
        53 => {
            let s = vm.to_rust_string(&v)?;
            set_attr(vm, n, "slot", &s);
        }
        60 => {
            let s = if v.is_nullish() { String::new() } else { vm.to_rust_string(&v)? };
            let h = host(vm);
            let is_select = h.doc.is_tag(n, "select");
            let is_option = h.doc.is_tag(n, "option");
            if is_option {
                set_attr(vm, n, "value", &s);
            } else if let Some(e) = h.doc.element_mut(n) {
                e.value = Some(s);
                h.doc.form_generation = h.doc.form_generation.wrapping_add(1);
                if is_select {
                    h.doc.touch(5, n);
                }
            }
        }
        61 => {
            let b = v.truthy();
            let h = host(vm);
            let is_radio = h.doc.attr(n, "type").map(|t| t.eq_ignore_ascii_case("radio")).unwrap_or(false);
            if b && is_radio {
                let name = String::from(h.doc.attr(n, "name").unwrap_or(""));
                let f = form_of(h, n);
                let scope = if f != NONE { f } else { h.doc.owner_doc(n) };
                let peers: Vec<NodeId> = h.doc.descendants(scope).filter(|&d| h.doc.is_tag(d, "input") && h.doc.attr(d, "name") == Some(name.as_str()) && h.doc.attr(d, "type").map(|t| t.eq_ignore_ascii_case("radio")).unwrap_or(false)).collect();
                for p in peers {
                    if let Some(e) = h.doc.element_mut(p) {
                        e.checked = Some(false);
                    }
                }
            }
            if let Some(e) = h.doc.element_mut(n) {
                e.checked = Some(b);
            }
            h.doc.form_generation = h.doc.form_generation.wrapping_add(1);
            h.doc.touch(5, n);
        }
        62 => {
            if v.truthy() {
                let h = host(vm);
                let mut sel = h.doc.node(n).parent;
                while sel != NONE && !h.doc.is_tag(sel, "select") {
                    sel = h.doc.node(sel).parent;
                }
                let val = option_value(h, n);
                if let Some(e) = h.doc.element_mut(sel) {
                    e.value = Some(val);
                }
                h.doc.touch(5, n);
            }
        }
        63 => {
            let i = vm.to_number(&v)?;
            let h = host(vm);
            let opts = options_of(h, n);
            if i >= 0.0 && (i as usize) < opts.len() {
                let val = option_value(h, opts[i as usize]);
                if let Some(e) = h.doc.element_mut(n) {
                    e.value = Some(val);
                }
                h.doc.touch(5, n);
            }
        }
        68 => {
            let s = vm.to_rust_string(&v)?;
            if host(vm).doc.is_tag(n, "textarea") {
                host(vm).doc.set_text_content(n, &s);
            } else {
                set_attr(vm, n, "value", &s);
            }
        }
        69 => {
            if v.truthy() {
                set_attr(vm, n, "checked", "");
            } else {
                remove_attr(vm, n, "checked");
            }
        }
        72 => {
            let s = vm.to_rust_string(&v)?;
            host(vm).doc.set_text_content(n, &s);
        }
        102 => {
            if let Some(b) = node_of(vm, &v) {
                let h = host(vm);
                let html = h.doc.doc_element_of(n);
                let old = h.doc.body_of(n);
                if old != NONE {
                    h.doc.detach(old);
                }
                h.doc.append_child(html, b);
            }
        }
        103 => {
            let s = vm.to_rust_string(&v)?;
            let h = host(vm);
            let mut t = h.doc.first_by_tag(n, "title");
            if t == NONE {
                let head = h.doc.head_of(n);
                t = h.doc.create_element("title");
                if head != NONE {
                    h.doc.append_child(head, t);
                }
            }
            h.doc.set_text_content(t, &s);
            // only the page's own title is the tab's
            if n == h.doc.root && h.realm == 0 {
                h.out.title = Some(s);
            }
        }
        105 => {
            let s = vm.to_rust_string(&v)?;
            let first = s.split(';').next().unwrap_or("");
            if let Some((k, val)) = first.split_once('=') {
                let (k, val) = (String::from(k.trim()), String::from(val.trim()));
                let expired = s.to_ascii_lowercase().contains("max-age=0") || s.to_ascii_lowercase().contains("expires=thu, 01 jan 1970");
                let h = host(vm);
                h.cookies.retain(|(x, _)| *x != k);
                if !expired {
                    h.cookies.push((k, val));
                }
                if h.out.cookie_writes.len() < 100 {
                    h.out.cookie_writes.push(s.clone());
                }
            }
        }
        126 => {
            let s = vm.to_rust_string(&v)?;
            let de = host(vm).doc.doc_element_of(n);
            set_attr(vm, de, "dir", &s);
        }
        _ => {}
    }
    Ok(Value::Undefined)
}

// ---------------------------------------------------------------- methods

fn method(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = this_node(vm, info)?;
    let d = info.data;
    let a0 = arg(args, 0);
    let a1 = arg(args, 1);
    match d {
        0 => {
            let Some(c) = node_of(vm, &a0) else { return vm.throw_type("Failed to execute 'appendChild' on 'Node': parameter 1 is not of type 'Node'.") };
            insert(vm, n, c, NONE)?;
            Ok(a0)
        }
        1 => {
            let Some(c) = node_of(vm, &a0) else { return vm.throw_type("Failed to execute 'insertBefore' on 'Node': parameter 1 is not of type 'Node'.") };
            let before = node_of(vm, &a1).unwrap_or(NONE);
            insert(vm, n, c, before)?;
            Ok(a0)
        }
        2 => {
            let Some(c) = node_of(vm, &a0) else { return vm.throw_type("Failed to execute 'removeChild' on 'Node': parameter 1 is not of type 'Node'.") };
            if host(vm).doc.node(c).parent != n {
                let p = vm.intr.error_proto;
                return Err(vm.make_error(p, "NotFoundError: The node to be removed is not a child of this node."));
            }
            remove_node(vm, c);
            Ok(a0)
        }
        3 => {
            let (Some(new), Some(old)) = (node_of(vm, &a0), node_of(vm, &a1)) else { return vm.throw_type("replaceChild: not a node") };
            let next = host(vm).doc.node(old).next;
            remove_node(vm, old);
            let before = if next == new { host(vm).doc.node(new).next } else { next };
            insert(vm, n, new, before)?;
            Ok(a1)
        }
        4 => {
            let c = host(vm).doc.clone_node(n, a0.truthy());
            // wrappers are not cloned; value/checked state is (Element clone)
            Ok(wrap(vm, c))
        }
        5 => {
            let Some(c) = node_of(vm, &a0) else { return Ok(Value::Bool(false)) };
            Ok(Value::Bool(host(vm).doc.is_ancestor(n, c)))
        }
        6 => Ok(Value::Bool(host(vm).doc.node(n).first_child != NONE)),
        7 => {
            let h = host(vm);
            let mut c = n;
            while h.doc.node(c).parent != NONE {
                c = h.doc.node(c).parent;
            }
            Ok(wrap(vm, c))
        }
        8 => {
            let Some(o) = node_of(vm, &a0) else { return Ok(Value::Bool(false)) };
            let h = host(vm);
            Ok(Value::Bool(h.doc.outer_html(n) == h.doc.outer_html(o)))
        }
        9 => Ok(Value::Undefined),
        10 => {
            let Some(o) = node_of(vm, &a0) else { return Ok(Value::Number(1.0)) };
            let h = host(vm);
            if o == n {
                return Ok(Value::Number(0.0));
            }
            if h.doc.is_ancestor(n, o) {
                return Ok(Value::Number(20.0));
            }
            if h.doc.is_ancestor(o, n) {
                return Ok(Value::Number(10.0));
            }
            // document order (in the tree both are in: the page's or a frame's)
            let order: Vec<NodeId> = h.doc.descendants(h.doc.top_of(n)).collect();
            let pn = order.iter().position(|&x| x == n);
            let po = order.iter().position(|&x| x == o);
            Ok(Value::Number(match (pn, po) {
                (Some(a), Some(b)) => {
                    if b < a {
                        2.0
                    } else {
                        4.0
                    }
                }
                _ => 1.0 + 32.0,
            }))
        }
        11 => Ok(Value::Bool(node_of(vm, &a0) == Some(n))),
        110 => {
            let s = vm.to_rust_string(&a0)?;
            let cur = match &host(vm).doc.node(n).data {
                NodeData::Text(t) | NodeData::Comment(t) => t.clone(),
                _ => String::new(),
            };
            host(vm).doc.set_text(n, &format!("{}{}", cur, s));
            Ok(Value::Undefined)
        }
        111 => {
            let off = vm.to_number(&a0)? as usize;
            let h = host(vm);
            let t = match &h.doc.node(n).data {
                NodeData::Text(t) => t.clone(),
                _ => return Ok(Value::Undefined),
            };
            let split = t.char_indices().nth(off).map(|(i, _)| i).unwrap_or(t.len());
            let (a, b) = t.split_at(split);
            let (a, b) = (String::from(a), String::from(b));
            h.doc.set_text(n, &a);
            let nt = h.doc.create_text(&b);
            let parent = h.doc.node(n).parent;
            let next = h.doc.node(n).next;
            if parent != NONE {
                h.doc.insert_before(parent, nt, next);
            }
            Ok(wrap(vm, nt))
        }
        20 | 52 => {
            let name = vm.to_rust_string(if d == 52 { &a1 } else { &a0 })?.to_ascii_lowercase();
            let h = host(vm);
            Ok(match h.doc.attr(n, &name).or_else(|| h.doc.element(n).and_then(|e| e.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(&name)).map(|(_, v)| v.as_str()))) {
                Some(v) => Value::string(String::from(v)),
                None => Value::Null,
            })
        }
        21 | 53 => {
            let (nv, vv) = if d == 53 { (&a1, arg(args, 2)) } else { (&a0, a1.clone()) };
            let name = vm.to_rust_string(nv)?;
            let val = vm.to_rust_string(&vv)?;
            set_attr(vm, n, &name, &val);
            Ok(Value::Undefined)
        }
        22 | 54 => {
            let name = vm.to_rust_string(if d == 54 { &a1 } else { &a0 })?;
            remove_attr(vm, n, &name);
            Ok(Value::Undefined)
        }
        23 | 55 => {
            let name = vm.to_rust_string(if d == 55 { &a1 } else { &a0 })?.to_ascii_lowercase();
            Ok(Value::Bool(host(vm).doc.attr(n, &name).is_some()))
        }
        24 => {
            let name = vm.to_rust_string(&a0)?;
            let has = host(vm).doc.attr(n, &name.to_ascii_lowercase()).is_some();
            let want = if args.len() > 1 { a1.truthy() } else { !has };
            if want {
                if !has {
                    set_attr(vm, n, &name, "");
                }
            } else if has {
                remove_attr(vm, n, &name);
            }
            Ok(Value::Bool(want))
        }
        25 => {
            let names: Vec<Value> = host(vm).doc.element(n).map(|e| e.attrs.iter().map(|(k, _)| Value::string(k.clone())).collect()).unwrap_or_default();
            Ok(Value::Object(vm.new_array(names)))
        }
        26 | 27 => {
            let s = vm.to_rust_string(&a0)?;
            let r = query(vm, n, &s, d == 26)?;
            if d == 26 {
                Ok(wrap(vm, r.first().copied().unwrap_or(NONE)))
            } else {
                Ok(node_list(vm, r))
            }
        }
        28 | 29 => {
            let t = vm.to_rust_string(&a0)?;
            let t = if d == 28 { t.to_ascii_lowercase() } else { t };
            let kind = (d - 28) as u8;
            let h = host(vm);
            let gen = h.doc.generation;
            // the same question while nothing in the document changed: the same answer (J1.3)
            if let Some(e) = h.by_name.iter().find(|e| e.0 == n && e.1 == kind && e.3 == gen && e.2 == t) {
                let list = e.4.clone();
                return Ok(node_list(vm, list));
            }
            let list: Vec<NodeId> = if d == 28 {
                h.doc.descendants(n).filter(|&x| h.doc.element(x).map(|e| t == "*" || e.name.eq_ignore_ascii_case(&t)).unwrap_or(false)).collect()
            } else {
                let classes: Vec<&str> = t.split_ascii_whitespace().collect();
                h.doc.descendants(n).filter(|&x| h.doc.element(x).map(|e| !classes.is_empty() && classes.iter().all(|c| e.has_class(c))).unwrap_or(false)).collect()
            };
            h.by_name.retain(|e| e.3 == gen);
            if h.by_name.len() >= 16 {
                h.by_name.remove(0);
            }
            h.by_name.push((n, kind, t, gen, list.clone()));
            Ok(node_list(vm, list))
        }
        30 => {
            let s = vm.to_rust_string(&a0)?;
            let sels = parse_selectors(vm, &s)?;
            let h = host(vm);
            let mut c = n;
            while c != NONE {
                if matches_scoped(h, c, &sels, n) {
                    return Ok(wrap(vm, c));
                }
                c = h.doc.node(c).parent;
            }
            Ok(Value::Null)
        }
        31 => {
            let s = vm.to_rust_string(&a0)?;
            let sels = parse_selectors(vm, &s)?;
            Ok(Value::Bool(matches_any(host(vm), n, &sels)))
        }
        32 | 33 => {
            let nodes = nodes_arg(vm, args)?;
            let before = if d == 33 { host(vm).doc.node(n).first_child } else { NONE };
            for c in nodes {
                insert(vm, n, c, before)?;
            }
            Ok(Value::Undefined)
        }
        34 | 35 => {
            let nodes = nodes_arg(vm, args)?;
            let parent = host(vm).doc.node(n).parent;
            if parent == NONE {
                return Ok(Value::Undefined);
            }
            let before = if d == 34 { n } else { host(vm).doc.node(n).next };
            for c in nodes {
                insert(vm, parent, c, before)?;
            }
            Ok(Value::Undefined)
        }
        36 => {
            if host(vm).doc.node(n).parent != NONE {
                remove_node(vm, n);
            }
            Ok(Value::Undefined)
        }
        37 => {
            let nodes = nodes_arg(vm, args)?;
            let parent = host(vm).doc.node(n).parent;
            if parent == NONE {
                return Ok(Value::Undefined);
            }
            let next = host(vm).doc.node(n).next;
            remove_node(vm, n);
            for c in nodes {
                insert(vm, parent, c, next)?;
            }
            Ok(Value::Undefined)
        }
        38 => {
            let nodes = nodes_arg(vm, args)?;
            let kids: Vec<NodeId> = host(vm).doc.children(n).collect();
            for k in kids {
                remove_node(vm, k);
            }
            for c in nodes {
                insert(vm, n, c, NONE)?;
            }
            Ok(Value::Undefined)
        }
        39 | 40 | 41 => {
            let pos = vm.to_rust_string(&a0)?.to_ascii_lowercase();
            let node = match d {
                39 => {
                    let html = vm.to_rust_string(&a1)?;
                    let h = host(vm);
                    let frag = h.doc.create_fragment();
                    crate::html::parse_fragment(&mut host(vm).doc, frag, &html);
                    frag
                }
                40 => match node_of(vm, &a1) {
                    Some(x) => x,
                    None => return Ok(Value::Null),
                },
                _ => {
                    let t = vm.to_rust_string(&a1)?;
                    host(vm).doc.create_text(&t)
                }
            };
            let h = host(vm);
            let parent = h.doc.node(n).parent;
            match pos.as_str() {
                "beforebegin" if parent != NONE => insert(vm, parent, node, n)?,
                "afterbegin" => {
                    let f = h.doc.node(n).first_child;
                    insert(vm, n, node, f)?
                }
                "beforeend" => insert(vm, n, node, NONE)?,
                "afterend" if parent != NONE => {
                    let nx = h.doc.node(n).next;
                    insert(vm, parent, node, nx)?
                }
                _ => {}
            }
            Ok(if d == 40 { a1 } else { Value::Undefined })
        }
        42 | 43 => {
            let r = rect(vm, n);
            let (sx, sy) = host(vm).scroll;
            let fixed = is_fixed_ancestor(vm, n);
            let (x, y, w, hh) = r.unwrap_or((0.0, 0.0, 0.0, 0.0));
            let (x, y) = if fixed { (x, y) } else { (x - sx, y - sy) };
            let rv = dom_rect(vm, x, y, w, hh);
            if d == 43 {
                let items = if r.is_some() { alloc::vec![rv] } else { Vec::new() };
                return Ok(Value::Object(vm.new_array(items)));
            }
            Ok(rv)
        }
        44 => {
            // scrollIntoView: first the nearest box that scrolls its own content brings the
            // element to its top, then the page scrolls to where the element ends up
            let Some((_, y, _, _)) = rect(vm, n) else { return Ok(Value::Undefined) };
            let h = host(vm);
            let mut found: Option<(NodeId, f32, f32, bool)> = None;
            if !h.layout.is_null() {
                let lr = unsafe { &*h.layout };
                if !lr.list.scrollers.is_empty() {
                    let (mut p, mut guard) = (h.doc.node(n).parent, 0);
                    while p != NONE && guard < 1000 {
                        if let Some(s) = lr.scroller(p) {
                            found = Some((p, s.pos.1 + (y - s.y), s.pos.1, s.fixed));
                            break;
                        }
                        p = h.doc.node(p).parent;
                        guard += 1;
                    }
                }
            }
            let mut page_y = Some(y);
            if let Some((p, want, was, fixed)) = found {
                set_elem_scroll(vm, p, None, Some(want));
                let now = host(vm).doc.scroll_of(p).1;
                page_y = if fixed { None } else { Some(y - (now - was)) };
            }
            if let Some(py) = page_y {
                host(vm).out.scroll_to = Some((0.0, py));
            }
            Ok(Value::Undefined)
        }
        45 | 65 => {
            // scrollTo / scroll (45), scrollBy (65) on an element's own box
            let (x, y) = scroll_args(vm, &a0, &a1)?;
            let h = host(vm);
            let root = h.my_root();
            if n == h.doc.doc_element_of(root) || n == h.doc.body_of(root) {
                let (sx, sy) = h.scroll;
                let (nx, ny) = if d == 65 { (sx + x.unwrap_or(0.0), sy + y.unwrap_or(0.0)) } else { (x.unwrap_or(sx), y.unwrap_or(sy)) };
                h.out.scroll_to = Some((nx, ny));
                h.scroll = (nx, ny);
            } else if d == 65 {
                let (ox, oy) = elem_scroll(vm, n);
                set_elem_scroll(vm, n, x.map(|v| ox + v), y.map(|v| oy + v));
            } else {
                set_elem_scroll(vm, n, x, y);
            }
            Ok(Value::Undefined)
        }
        46 => {
            let old = host(vm).focus;
            if old != n {
                host(vm).focus = n;
                host(vm).out.focus = Some(n);
                if old != NONE {
                    let ow = wrap(vm, old);
                    Script::call_global(vm, "__fireFocus", &[ow, Value::str("blur")]);
                }
                let w = wrap(vm, n);
                Script::call_global(vm, "__fireFocus", &[w, Value::str("focus")]);
            }
            Ok(Value::Undefined)
        }
        47 => {
            if host(vm).focus == n {
                host(vm).focus = NONE;
                host(vm).out.focus = Some(NONE);
                let w = wrap(vm, n);
                Script::call_global(vm, "__fireFocus", &[w, Value::str("blur")]);
            }
            Ok(Value::Undefined)
        }
        48 => {
            let w = wrap(vm, n);
            Script::call_global(vm, "__synthClick", &[w]);
            Ok(Value::Undefined)
        }
        49 => {
            // shadow DOM is flattened: the host element is its own shadow root
            set_attr(vm, n, "data-shadow-root", "");
            Ok(wrap(vm, n))
        }
        51 => Ok(Value::Bool(host(vm).doc.element(n).map(|e| !e.attrs.is_empty()).unwrap_or(false))),
        56 => {
            let p = vm.new_promise();
            let e = vm.type_error("Fullscreen is not supported");
            vm.reject_promise(p, e);
            Ok(Value::Object(p))
        }
        57 => Ok(Value::Undefined),
        58 => Ok(Value::Bool(false)),
        59 => {
            host(vm).focus = n;
            Ok(Value::Undefined)
        }
        60 => {
            // form.requestSubmit(submitter): fires `submit` (the page may cancel it), then
            // the browser builds the request
            let h = host(vm);
            let f = if h.doc.is_tag(n, "form") { n } else { form_of(h, n) };
            if f != NONE {
                let w = wrap(vm, f);
                let s = if node_of(vm, &a0).is_some() { a0 } else { Value::Null };
                Script::call_global(vm, "__formSubmit", &[w, s]);
            }
            Ok(Value::Undefined)
        }
        86 => {
            // form.submit(): sends the form as it is - no `submit` event (a page calls it from
            // its own submit handler: Facebook's login encrypts the password there and then
            // calls submit(); an event would start that handler again, forever). A form
            // that is not in the document is not sent (browsers do the same).
            let h = host(vm);
            let f = if h.doc.is_tag(n, "form") { n } else { form_of(h, n) };
            if f != NONE && h.doc.is_connected(f) {
                h.out.form_submit = Some((f, NONE));
            }
            Ok(Value::Undefined)
        }
        61 => {
            let h = host(vm);
            let fields: Vec<NodeId> = h.doc.descendants(n).filter(|&x| matches!(h.doc.tag(x), "input" | "textarea" | "select")).collect();
            for f in fields {
                if let Some(e) = h.doc.element_mut(f) {
                    e.value = None;
                    e.checked = None;
                }
            }
            h.doc.form_generation = h.doc.form_generation.wrapping_add(1);
            Ok(Value::Undefined)
        }
        62 => Ok(Value::Bool(true)),
        63 => Ok(Value::Null),
        64 => Ok(Value::str("data:,")),
        65 => {
            let p = vm.new_promise();
            vm.fulfill_promise(p, Value::Undefined);
            Ok(Value::Object(p))
        }
        66 => Ok(Value::str("")),
        67 => {
            set_attr(vm, n, "open", "");
            Ok(Value::Undefined)
        }
        68 => {
            remove_attr(vm, n, "open");
            let w = wrap(vm, n);
            Script::call_global(vm, "__fireSimple", &[w, Value::str("close")]);
            Ok(Value::Undefined)
        }
        69 | 70 => {
            // select.item / namedItem
            let h = host(vm);
            let opts = options_of(h, n);
            if d == 69 {
                let i = vm.to_number(&a0)?;
                let o = if i >= 0.0 { opts.get(i as usize).copied().unwrap_or(NONE) } else { NONE };
                return Ok(wrap(vm, o));
            }
            let nm = vm.to_rust_string(&a0)?;
            let h = host(vm);
            let o = opts.into_iter().find(|&o| h.doc.attr(o, "id") == Some(nm.as_str()) || h.doc.attr(o, "name") == Some(nm.as_str())).unwrap_or(NONE);
            Ok(wrap(vm, o))
        }
        71 => {
            // select.add(option)
            if let Some(o) = node_of(vm, &a0) {
                insert(vm, n, o, NONE)?;
            }
            Ok(Value::Undefined)
        }
        72 => {
            let p = vm.new_promise();
            vm.fulfill_promise(p, Value::Undefined);
            Ok(Value::Object(p))
        }
        // ---- document
        80 => {
            let id = vm.to_rust_string(&a0)?;
            let h = host(vm);
            let r = if n == h.doc.root {
                h.doc.get_element_by_id(&id)
            } else {
                h.doc.descendants(n).find(|&x| h.doc.element(x).map(|e| e.id == id).unwrap_or(false)).unwrap_or(NONE)
            };
            Ok(wrap(vm, r))
        }
        81 | 82 => {
            let (name, svg) = if d == 82 {
                let ns = if a0.is_nullish() { String::new() } else { vm.to_rust_string(&a0)? };
                (vm.to_rust_string(&a1)?, ns.contains("svg"))
            } else {
                (vm.to_rust_string(&a0)?, false)
            };
            let mut e = Element::new(&if svg { name.clone() } else { name.to_ascii_lowercase() });
            e.foreign = svg;
            let c = host(vm).doc.create_element_with(e);
            let w = wrap(vm, c);
            if name.contains('-') {
                Script::call_global(vm, "__upgrade", &[w.clone()]);
            }
            Ok(w)
        }
        83 => {
            let s = vm.to_rust_string(&a0)?;
            let c = host(vm).doc.create_text(&s);
            Ok(wrap(vm, c))
        }
        84 => {
            let s = vm.to_rust_string(&a0)?;
            let c = host(vm).doc.create_comment(&s);
            Ok(wrap(vm, c))
        }
        85 => {
            let c = host(vm).doc.create_fragment();
            Ok(wrap(vm, c))
        }
        88 | 96 => {
            let x = vm.to_number(&a0)? as f32;
            let y = vm.to_number(&a1)? as f32;
            let h = host(vm);
            let (ox, oy) = h.frame_origin;
            let hit = if h.layout.is_null() { NONE } else { unsafe { (*h.layout).hit(x + h.scroll.0 + ox, y + h.scroll.1 + oy, &h.doc) } };
            // what this document has there: the node, or its iframe when the point is over a
            // frame's content (never a node of another document)
            let my_root = h.my_root();
            let hit = crate::frames::in_doc(&h.doc, hit, my_root);
            if d == 96 {
                let mut list = Vec::new();
                let mut c = hit;
                while c != NONE {
                    if h.doc.node(c).is_element() {
                        list.push(c);
                    }
                    c = h.doc.node(c).parent;
                }
                return Ok(node_list(vm, list));
            }
            Ok(wrap(vm, hit))
        }
        89 | 97 => {
            let mut s = String::new();
            for a in args {
                s.push_str(&vm.to_rust_string(a)?);
            }
            if d == 97 {
                s.push('\n');
            }
            if host(vm).doc.frame_owner(n) != NONE {
                frame_write(vm, n, Some(&s));
            } else {
                document_write(vm, &s)?;
            }
            Ok(Value::Undefined)
        }
        98 => {
            // document.open(): a frame's document starts over (empty) and takes what is
            // written until close(); the page's own document keeps its content
            if host(vm).doc.frame_owner(n) != NONE {
                frame_write(vm, n, None);
            }
            Ok(info.this.clone())
        }
        90 => {
            // document.close(): a frame's document is complete: its `load` fires
            let h = host(vm);
            let owner = h.doc.frame_owner(n);
            if let Some(f) = h.doc.frames.get_mut(&owner) {
                if f.writing.take().is_some() {
                    f.load_pending = true;
                }
            }
            Ok(Value::Undefined)
        }
        91 => {
            let Some(src) = node_of(vm, &a0) else { return vm.throw_type("importNode: not a node") };
            let c = host(vm).doc.clone_node(src, a1.truthy());
            Ok(wrap(vm, c))
        }
        92 => Ok(a0),
        93 => Ok(Value::Bool(true)),
        94 => Ok(Value::Bool(false)),
        95 => {
            let nm = vm.to_rust_string(&a0)?;
            let h = host(vm);
            let list: Vec<NodeId> = h.doc.descendants(n).filter(|&x| h.doc.attr(x, "name") == Some(nm.as_str())).collect();
            Ok(node_list(vm, list))
        }
        _ => Ok(Value::Undefined),
    }
}

fn is_fixed_ancestor(vm: &mut Vm, n: NodeId) -> bool {
    let h = host(vm);
    if h.styles.is_null() {
        return false;
    }
    let styles = unsafe { &*h.styles };
    let mut c = n;
    let mut k = 0;
    while c != NONE && k < 200 {
        if let Some(s) = styles.get(c) {
            if s.position == crate::css::style::Position::Fixed {
                return true;
            }
        }
        c = h.doc.node(c).parent;
        k += 1;
    }
    false
}

/// document.write: during loading, insert after the running script; later, append to body.
fn document_write(vm: &mut Vm, html: &str) -> JsResult<()> {
    let h = host(vm);
    let cs = h.current_script;
    let frag = h.doc.create_fragment();
    crate::html::parse_fragment(&mut host(vm).doc, frag, html);
    let h = host(vm);
    if cs != NONE && h.doc.node(cs).parent != NONE {
        let parent = h.doc.node(cs).parent;
        // keep order across several writes: insert before the script's next sibling
        // marker stored as the last inserted node
        let next = h.doc.node(cs).next;
        insert(vm, parent, frag, next)?;
    } else {
        let b = h.doc.body_of(h.my_root());
        if b != NONE {
            insert(vm, b, frag, NONE)?;
        }
    }
    Ok(())
}

/// `iframe.contentWindow` (`frame_document`'s window): the prelude's window object of the
/// frame (same object every time), null for an element that is no iframe in the page.
pub(crate) fn frame_window(vm: &mut Vm, iframe: NodeId) -> Value {
    let h = host(vm);
    if !h.doc.is_tag(iframe, "iframe") || !h.doc.is_connected(iframe) {
        return Value::Null;
    }
    let w = wrap(vm, iframe);
    Script::call_global(vm, "__frameWin", &[w]).unwrap_or(Value::Null)
}

/// `iframe.contentDocument`: the frame's document when the page may reach it (same origin),
/// null otherwise. An iframe in the page always has one: an empty document until its page
/// arrives (made now if the host has not seen the iframe yet).
pub(crate) fn frame_document(vm: &mut Vm, iframe: NodeId) -> Value {
    let root = frame_doc_node(vm, iframe);
    if root == NONE {
        return Value::Null;
    }
    wrap(vm, root)
}

/// The frame's document node for `frame_document` (NONE = none / not reachable).
pub(crate) fn frame_doc_node(vm: &mut Vm, iframe: NodeId) -> NodeId {
    let h = host(vm);
    if !h.doc.is_tag(iframe, "iframe") || !h.doc.is_connected(iframe) {
        return NONE;
    }
    let (url, base) = (h.url.clone(), h.base.clone());
    if !crate::frames::accessible(&h.doc, iframe, &url, &base) {
        return NONE;
    }
    if !h.doc.frames.contains_key(&iframe) {
        crate::frames::attach_one(&mut h.doc, iframe, &url);
    }
    h.doc.frames.get(&iframe).map(|f| f.root).unwrap_or(NONE)
}

/// `document.open()` (`text` None) / `write(text)` on a frame's document: the frame document
/// is parsed again from everything written since the open (a write with no open opens).
fn frame_write(vm: &mut Vm, root: NodeId, text: Option<&str>) {
    let h = host(vm);
    let owner = h.doc.frame_owner(root);
    let Some(f) = h.doc.frames.get_mut(&owner) else { return };
    let src = match (f.writing.as_mut(), text) {
        (Some(buf), Some(t)) => {
            buf.push_str(t);
            buf.clone()
        }
        (_, t) => {
            let s = String::from(t.unwrap_or(""));
            f.writing = Some(s.clone());
            f.load_pending = false;
            s
        }
    };
    super::frame_diag(vm, owner, 9, "a script writes the frame's document (document.open / write)");
    let h = host(vm);
    crate::html::parse_document_into(&mut h.doc, root, &src);
    // frames of the old content go; the new content's iframes get theirs
    let page_url = h.url.clone();
    crate::frames::attach_inline(&mut h.doc, &page_url);
    mo_note(vm, 0, root, None, &[], &[]);
}

#[allow(dead_code)]
fn unused(_o: Obj) {}
