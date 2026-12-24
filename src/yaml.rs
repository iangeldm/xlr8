//! Reading YAML that others wrote. `yaml-rust2` calls itself for every level
//! of a document and copies what each alias stands for, so a small file could
//! use up the stack, which ends the program, or the memory.

use std::collections::HashMap;

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::{ScanError, Yaml, YamlLoader};

/// Levels of lists and maps.
const MAX_DEPTH: usize = 128;
/// Values, with those of every alias.
const MAX_NODES: usize = 2_000_000;

/// The documents of `text`; `None` when it is nested or repeated beyond any
/// real file.
pub fn load(text: &str) -> Option<Result<Vec<Yaml>, ScanError>> {
    // With the same parser as below: `load_from_str` is a second copy of it in
    // the binary.
    within_limits(text).then(|| YamlLoader::load_from_parser(&mut Parser::new_from_str(text)))
}

/// Walks the events, which takes no recursion. A mistake in the text is for
/// the loader to tell.
fn within_limits(text: &str) -> bool {
    let mut parser = Parser::new_from_str(text);
    // The anchor and the size of each open list or map.
    let mut open: Vec<(usize, usize)> = vec![(0, 0)];
    let mut sizes: HashMap<usize, usize> = HashMap::new();
    let mut total = 0usize;
    while let Ok((event, _)) = parser.next_token() {
        let (anchor, size) = match event {
            Event::StreamEnd => return true,
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                open.push((anchor, 1));
                if open.len() > MAX_DEPTH {
                    return false;
                }
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => open.pop().unwrap_or_default(),
            Event::Scalar(_, _, anchor, _) => (anchor, 1),
            Event::Alias(id) => (0, sizes.get(&id).copied().unwrap_or(1)),
            _ => continue,
        };
        if anchor > 0 {
            sizes.insert(anchor, size);
            // The loader keeps a copy.
            total = total.saturating_add(size);
        }
        if let Some((_, parent)) = open.last_mut() {
            *parent = parent.saturating_add(size);
            total = total.max(*parent);
        }
        if total > MAX_NODES {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_writes_is_refused() {
        assert!(load("a: [1, {b: &x 2}]\nc: *x\n").is_some_and(|r| r.is_ok()));
        assert!(load("a: [1\n").is_some_and(|r| r.is_err()));
        // It ended the program.
        assert!(load(&"- ".repeat(20_000)).is_none());
        // The parser has a limit of its own for these.
        assert!(load(&"[".repeat(20_000)).is_none_or(|r| r.is_err()));
        let mut bomb = "a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n".to_owned();
        for i in 1..12 {
            let of = vec![format!("*a{}", i - 1); 10].join(", ");
            bomb.push_str(&format!("a{i}: &a{i} [{of}]\n"));
        }
        assert!(load(&bomb).is_none());
    }
}
