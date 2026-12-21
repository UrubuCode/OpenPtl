//! Source checks for a Slint trap: assigning to a bound property.
//!
//! In Slint an assignment replaces the binding for good. `property <D> edited:
//! root.draft;` followed by `value <=> root.edited.title` stops following
//! `draft` at the first keystroke, so a form reopened for another record shows
//! and saves the previous one. A `Timer` whose `running:` is bound in the body and
//! then set through its id has the same fate. Neither fails to compile.
//!
//! Two narrow rules, because the naive "bound property that is ever assigned"
//! gives dozens of hits that are mostly legitimate local state:
//!
//! * **B** - a draft copy (`property <T> x: <expr>` with fields written through
//!   `root.x.field`) must be reseeded as a whole, `root.x = ...`.
//! * **C** - an element property bound in the body and assigned through the
//!   element's id.

use std::fs;

use super::slint_lint_tests::slint_files;

/// The code of a line: no comment, trimmed.
fn code(line: &str) -> &str {
    line.split("//").next().unwrap_or("").trim()
}

/// `(name, value)` when the line starts with `name:` and a value (a binding).
fn binding_parts(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.split_once(':')?;
    let name_ok = !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    (name_ok && !rest.starts_with('=') && !rest.trim().is_empty())
        .then_some((name, rest.trim().trim_end_matches(';').trim()))
}

fn binding_name(line: &str) -> Option<&str> {
    binding_parts(line).map(|(name, _)| name)
}

/// A constant: replacing it by an assignment loses nothing, because it was
/// never following anything. The Timer shape that matters is bound to an
/// expression.
fn is_literal(value: &str) -> bool {
    matches!(value, "true" | "false")
        || value.starts_with('"')
        || value
            .trim_start_matches('-')
            .starts_with(|c: char| c.is_ascii_digit())
}

/// Private `property <T> name: expr;` declarations: the name.
fn private_bound_properties(source: &str) -> Vec<String> {
    source
        .lines()
        .map(code)
        .filter_map(|line| {
            let rest = line.strip_prefix("property ")?;
            let (_, after) = rest.split_once('>')?;
            binding_name(after.trim()).map(str::to_string)
        })
        .collect()
}

/// Whether `root.<name>.<field>` is written somewhere: `= v` or `<=>`.
fn writes_a_field(source: &str, name: &str) -> bool {
    let needle = format!("root.{name}.");
    source.lines().map(code).any(|line| {
        if line.contains(&format!("<=> {needle}")) {
            return true;
        }
        let Some(at) = line.find(&needle) else {
            return false;
        };
        let tail = line[at + needle.len()..]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-')
            .trim_start();
        (tail.starts_with('=') && !tail.starts_with("==")) || tail.starts_with("<=>")
    })
}

/// Whether `root.<name> = ...` reseeds the whole value somewhere.
fn reseeds(source: &str, name: &str) -> bool {
    let needle = format!("root.{name} =");
    source.lines().map(code).any(|line| {
        line.find(&needle)
            .is_some_and(|at| !line[at + needle.len()..].starts_with('='))
    })
}

/// Copies the rule found that are real and not fixed yet, so the test can stay
/// green and trusted: each one is a bug to fix, and the entry goes with the fix.
/// Empty, and it should stay empty. An entry here is a page that silently
/// keeps the previous record's edits; the one that was here (the settings
/// page holding another vault's draft after a switch) is fixed.
const KNOWN_UNFIXED: &[(&str, &str)] = &[];

/// Rule B, on one source: the properties that copy something, get fields written, and
/// are never reseeded whole.
fn unseeded_copies(source: &str) -> Vec<String> {
    private_bound_properties(source)
        .into_iter()
        .filter(|name| writes_a_field(source, name) && !reseeds(source, name))
        .collect()
}

/// Rule C, on one source: `(id, property)` bound in the element's body and assigned
/// through the id.
fn assigned_bindings(source: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = source.lines().map(code).collect();
    let mut out = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let Some((id, rest)) = line.split_once(" := ") else {
            continue;
        };
        if id.contains(' ') || !rest.trim_end().ends_with('{') {
            continue;
        }
        let mut depth = 0i32;
        for line in &lines[start..] {
            if depth == 1 {
                if let Some((name, _)) = binding_parts(line).filter(|(_, value)| !is_literal(value))
                {
                    let assign = format!("{id}.{name} =");
                    let assigned = lines.iter().any(|other| {
                        other
                            .find(&assign)
                            .is_some_and(|at| !other[at + assign.len()..].starts_with('='))
                    });
                    if assigned {
                        out.push((id.to_string(), name.to_string()));
                    }
                }
            }
            depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if depth <= 0 {
                break;
            }
        }
    }
    out
}

#[test]
fn a_draft_copy_is_reseeded_as_a_whole() {
    let mut found = Vec::new();
    for path in slint_files() {
        let source = fs::read_to_string(&path).unwrap_or_default();
        for name in unseeded_copies(&source) {
            let known = KNOWN_UNFIXED
                .iter()
                .any(|(file, prop)| path.ends_with(file) && *prop == name);
            if known {
                continue;
            }
            found.push(format!("{}: `{name}`", path.display()));
        }
    }
    assert!(
        found.is_empty(),
        "fields are written into a copy that is never reseeded; the first write breaks \
         its binding. Add `changed shown => {{ root.x = root.draft; }}`:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_bound_element_property_is_not_assigned_through_its_id() {
    let mut found = Vec::new();
    for path in slint_files() {
        let source = fs::read_to_string(&path).unwrap_or_default();
        for (id, name) in assigned_bindings(&source) {
            found.push(format!("{}: `{id}.{name}`", path.display()));
        }
    }
    assert!(
        found.is_empty(),
        "assigning replaces the binding in the body; derive it from a property instead:\n{}",
        found.join("\n")
    );
}

#[test]
fn rule_b_catches_the_copy_that_was_never_reseeded() {
    let broken = "property <D> edited: root.draft;\nUiField { value <=> root.edited.title; }";
    assert_eq!(unseeded_copies(broken), vec!["edited".to_string()]);

    let fixed = format!("{broken}\nchanged shown => {{ root.edited = root.draft; }}");
    assert!(unseeded_copies(&fixed).is_empty());

    let plain = "property <int> n: 3;\nclicked => { root.n = 4; }";
    assert!(
        unseeded_copies(plain).is_empty(),
        "a scalar has no fields to write"
    );
}

#[test]
fn rule_c_catches_the_timer_shape() {
    let broken = "t := Timer {\n    running: root.open;\n    interval: 1s;\n}\nclicked => { t.running = false; }";
    assert_eq!(
        assigned_bindings(broken),
        vec![("t".to_string(), "running".to_string())]
    );

    let fine = "t := Timer {\n    running: root.open;\n}\nclicked => { root.open = false; }";
    assert!(assigned_bindings(fine).is_empty());
}

#[test]
fn rule_c_leaves_a_constant_binding_alone() {
    // `running: false` follows nothing, so assigning it loses nothing. This is
    // how the file row's hold timer is driven, by hand, on purpose.
    let source = "hold := Timer {\n    running: false;\n}\nclicked => { hold.running = true; }";
    assert!(assigned_bindings(source).is_empty());
}
