//! Form submission (the request a browser builds when a form is sent): which form a field
//! belongs to, and the GET address / POST body of a submission. Shared by the hosts (Webly,
//! the host examples); `frames::target_of` says where the answer goes (the page or a frame).

use alloc::string::String;
use alloc::vec::Vec;

use crate::dom::{Document, NodeId, NONE};

/// The form `n` belongs to: `n` itself, the form its `form` attribute names (in its own
/// document: the page's or a frame's), or the nearest `<form>` around it.
pub fn form_of(doc: &Document, n: NodeId) -> NodeId {
    if doc.is_tag(n, "form") {
        return n;
    }
    if let Some(fid) = doc.attr(n, "form") {
        let f = doc.get_element_by_id_in(doc.owner_doc(n), fid);
        if f != NONE {
            return f;
        }
    }
    let mut c = doc.node(n).parent;
    while c != NONE {
        if doc.is_tag(c, "form") {
            return c;
        }
        c = doc.node(c).parent;
    }
    NONE
}

/// Switched off by its own `disabled` or by a disabled group around it.
pub fn is_disabled(doc: &Document, n: NodeId) -> bool {
    let mut c = n;
    while c != NONE {
        if doc.attr(c, "disabled").is_some() && (c == n || matches!(doc.tag(c), "fieldset" | "optgroup")) {
            return true;
        }
        c = doc.node(c).parent;
    }
    false
}

/// What choosing this `<option>` sends.
pub fn option_value(doc: &Document, o: NodeId) -> String {
    doc.attr(o, "value").map(String::from).unwrap_or_else(|| crate::dom::collapse_ws(&doc.text_content(o)))
}

/// A built submission.
pub struct Submission {
    /// GET: the address with the fields as its query; POST: the action address
    pub url: String,
    /// POST body (`application/x-www-form-urlencoded`), None for GET
    pub body: Option<String>,
    /// the form element
    pub form: NodeId,
}

/// Builds the GET address / POST body for submitting the form of `from` (a field or a submit
/// button: its name / value is sent; or the form itself). `page_base` is the page's base URL;
/// a form in a frame resolves its action against the frame document's. None: no form, or a
/// `javascript:` action.
pub fn submission(doc: &Document, page_base: &str, from: NodeId) -> Option<Submission> {
    let form = form_of(doc, from);
    if form == NONE {
        return None;
    }
    let base = crate::frames::base_of(doc, form, page_base);
    // a submit button's formaction / formmethod win over the form's
    let submitter = if from != form && matches!(doc.tag(from), "button" | "input") { from } else { NONE };
    let action = (if submitter != NONE { doc.attr(submitter, "formaction") } else { None }).or_else(|| doc.attr(form, "action")).map(|a| a.trim()).filter(|a| !a.is_empty());
    if action.map(|a| a.to_ascii_lowercase().starts_with("javascript:")).unwrap_or(false) {
        return None;
    }
    let action = match action {
        Some(a) => crate::url::resolve(&base, a),
        None => {
            // no action: the form's own document's address
            let root = doc.top_of(form);
            if root == doc.root {
                String::from(page_base)
            } else {
                crate::frames::doc_url(doc, root, page_base)
            }
        }
    };
    let method = (if submitter != NONE { doc.attr(submitter, "formmethod") } else { None }).or_else(|| doc.attr(form, "method")).unwrap_or("get");
    let post = method.trim().eq_ignore_ascii_case("post");
    let mut q = String::new();
    let add = |q: &mut String, k: &str, v: &str| {
        if k.is_empty() {
            return;
        }
        if !q.is_empty() {
            q.push('&');
        }
        crate::url::percent_encode_component(k, q);
        q.push('=');
        crate::url::percent_encode_component(v, q);
    };
    // the fields of the form's own document (a field may sit outside the form: form=id)
    let fields: Vec<NodeId> = doc.descendants(doc.top_of(form)).filter(|&d| matches!(doc.tag(d), "input" | "select" | "textarea" | "button") && form_of(doc, d) == form).collect();
    for d in fields {
        let Some(e) = doc.element(d) else { continue };
        if is_disabled(doc, d) {
            continue;
        }
        let name = e.attr("name").unwrap_or("");
        match e.name.as_str() {
            "input" => {
                let ty = e.attr("type").unwrap_or("text").to_ascii_lowercase();
                let value = e.value.clone().unwrap_or_else(|| String::from(e.attr("value").unwrap_or("")));
                match ty.as_str() {
                    "checkbox" | "radio" => {
                        if e.checked.unwrap_or_else(|| e.has_attr("checked")) {
                            add(&mut q, name, if e.attr("value").is_some() { &value } else { "on" });
                        }
                    }
                    "submit" | "image" | "button" | "reset" => {
                        if d == from && ty != "reset" && ty != "button" {
                            add(&mut q, name, &value);
                        }
                    }
                    "file" => {}
                    _ => add(&mut q, name, &value),
                }
            }
            "textarea" => {
                let v = e.value.clone().unwrap_or_else(|| doc.text_content(d));
                // line breaks travel as CR LF
                add(&mut q, name, &v.replace("\r\n", "\n").replace('\n', "\r\n"));
            }
            "select" if e.has_attr("multiple") => {
                for o in doc.descendants(d) {
                    if doc.is_tag(o, "option") && doc.attr(o, "selected").is_some() && !is_disabled(doc, o) {
                        add(&mut q, name, &option_value(doc, o));
                    }
                }
            }
            "select" => {
                let mut chosen = e.value.clone();
                if chosen.is_none() {
                    let mut first = None;
                    for o in doc.descendants(d) {
                        if doc.is_tag(o, "option") {
                            let v = option_value(doc, o);
                            if first.is_none() {
                                first = Some(v.clone());
                            }
                            if doc.attr(o, "selected").is_some() {
                                chosen = Some(v);
                                break;
                            }
                        }
                    }
                    if chosen.is_none() {
                        chosen = first;
                    }
                }
                add(&mut q, name, chosen.as_deref().unwrap_or(""));
            }
            "button" => {
                if d == from {
                    add(&mut q, name, e.attr("value").unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    if post {
        Some(Submission { url: action, body: Some(q), form })
    } else {
        let mut url = String::from(crate::url::without_fragment(&action));
        if let Some(i) = url.find('?') {
            url.truncate(i);
        }
        url.push('?');
        url.push_str(&q);
        Some(Submission { url, body: None, form })
    }
}
