//! Placeholder substitution, shared by every translated sentence.
//!
//! The same syntax Slint's own `@tr` uses, so one sentence reads the same
//! whether the interface or the domain renders it: `{}` takes the next
//! argument in order, `{0}` takes one by position, and `{n}` is the count of
//! a plural. `{{` and `}}` are the literal braces.
//!
//! Written here rather than pulled from a formatting crate because the set of
//! shapes is closed: a catalogue entry is a sentence with values dropped into
//! it, never an alignment or a precision.

/// Fills `template` with `arguments`, and `{n}` with `count` when given.
pub fn render(template: &str, arguments: &[String], count: Option<i64>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut next = 0usize;
    let mut rest = template.chars().peekable();

    while let Some(character) = rest.next() {
        match character {
            '{' if rest.peek() == Some(&'{') => {
                rest.next();
                out.push('{');
            }
            '}' if rest.peek() == Some(&'}') => {
                rest.next();
                out.push('}');
            }
            '{' => {
                let mut name = String::new();
                for inner in rest.by_ref() {
                    if inner == '}' {
                        break;
                    }
                    name.push(inner);
                }
                out.push_str(&resolve(&name, arguments, count, &mut next));
            }
            other => out.push(other),
        }
    }

    out
}

/// What one placeholder stands for. An unknown one renders as nothing rather
/// than as an error: a catalogue is translated by a person, and a typo in it
/// must not be able to take a screen down.
fn resolve(name: &str, arguments: &[String], count: Option<i64>, next: &mut usize) -> String {
    if name == "n" {
        return count.map(|value| value.to_string()).unwrap_or_default();
    }
    if name.is_empty() {
        let index = *next;
        *next += 1;
        return arguments.get(index).cloned().unwrap_or_default();
    }
    name.parse::<usize>()
        .ok()
        .and_then(|index| arguments.get(index).cloned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn an_empty_placeholder_takes_the_next_argument() {
        assert_eq!(
            render("{} and {}", &args(&["one", "two"]), None),
            "one and two"
        );
    }

    #[test]
    fn a_numbered_placeholder_may_repeat_and_reorder() {
        assert_eq!(render("{1}, {0}, {1}", &args(&["a", "b"]), None), "b, a, b");
    }

    #[test]
    fn the_count_has_its_own_name() {
        assert_eq!(render("{n} files", &[], Some(3)), "3 files");
    }

    #[test]
    fn a_doubled_brace_is_a_literal_one() {
        assert_eq!(render("{{{}}}", &args(&["x"]), None), "{x}");
    }

    /// A translator's typo must cost a word, never the screen.
    #[test]
    fn an_unknown_placeholder_renders_as_nothing() {
        assert_eq!(render("a {missing} b", &[], None), "a  b");
        assert_eq!(render("a {9} b", &args(&["x"]), None), "a  b");
    }
}
