use crate::error::A2uiError;
use crate::regex_guard::Node;
use crate::regex_guard::charset::CharSet;

pub(super) fn check_safety(node: &Node) -> Result<(), A2uiError> {
    match node {
        Node::Empty | Node::Assertion | Node::Atom(_) => Ok(()),
        Node::Group(inner) => check_safety(inner),
        Node::Alt(branches) => {
            for b in branches {
                check_safety(b)?;
            }
            Ok(())
        }
        Node::Quantified { inner, max, .. } => {
            check_safety(inner)?;
            let repeats_gt_1 = max.is_none_or(|m| m > 1);
            if repeats_gt_1 && contains_unbounded_quantifier(inner) {
                return Err(A2uiError::Expression {
                    message: "NESTED_QUANTIFIER: quantifier wraps an unbounded quantifier"
                        .to_string(),
                    function_call_id: None,
                });
            }
            if max.is_none() {
                check_overlapping_alternation(inner)?;
            }
            Ok(())
        }
        Node::Concat(items) => {
            for item in items {
                check_safety(item)?;
            }
            for i in 0..items.len() {
                let Some(left_set) = unbounded_atom_charset(&items[i]) else {
                    continue;
                };
                for right_item in items.iter().skip(i + 1) {
                    if let Some(right_set) = unbounded_atom_charset(right_item)
                        && left_set.overlaps(&right_set)
                    {
                        return Err(A2uiError::Expression {
                            message: "ADJACENT_OVERLAP: adjacent unbounded quantifiers share overlapping characters".to_string(),
                            function_call_id: None,
                        });
                    }
                    if !is_nullable(right_item) {
                        break;
                    }
                }
            }
            Ok(())
        }
    }
}

fn unwrap_group(mut node: &Node) -> &Node {
    loop {
        match node {
            Node::Group(inner) => node = inner,
            Node::Concat(items) if items.len() == 1 => node = &items[0],
            _ => return node,
        }
    }
}

fn contains_unbounded_quantifier(node: &Node) -> bool {
    match node {
        Node::Empty | Node::Assertion | Node::Atom(_) => false,
        Node::Group(inner) => contains_unbounded_quantifier(inner),
        Node::Quantified { inner, max, .. } => {
            max.is_none() || contains_unbounded_quantifier(inner)
        }
        Node::Concat(items) | Node::Alt(items) => items.iter().any(contains_unbounded_quantifier),
    }
}

fn check_overlapping_alternation(node: &Node) -> Result<(), A2uiError> {
    let unwrapped = unwrap_group(node);
    if let Node::Alt(branches) = unwrapped {
        let first_sets: Vec<CharSet> = branches.iter().map(first_charset).collect();
        for i in 0..first_sets.len() {
            for j in (i + 1)..first_sets.len() {
                if first_sets[i].overlaps(&first_sets[j]) {
                    return Err(A2uiError::Expression {
                        message: "OVERLAPPING_ALTERNATION: unbounded quantifier wraps alternation with overlapping branch starts".to_string(),
                        function_call_id: None,
                    });
                }
            }
        }
    }
    Ok(())
}

fn first_charset(node: &Node) -> CharSet {
    match unwrap_group(node) {
        Node::Empty | Node::Assertion | Node::Group(_) => CharSet::empty(),
        Node::Atom(s) => s.clone(),
        Node::Quantified { inner, .. } => first_charset(inner),
        Node::Alt(branches) => {
            let mut acc = CharSet::empty();
            for b in branches {
                acc.union_with(&first_charset(b));
            }
            acc
        }
        Node::Concat(items) => {
            let mut acc = CharSet::empty();
            for item in items {
                acc.union_with(&first_charset(item));
                if !is_nullable(item) {
                    break;
                }
            }
            acc
        }
    }
}

fn is_nullable(node: &Node) -> bool {
    match node {
        Node::Empty | Node::Assertion => true,
        Node::Atom(_) => false,
        Node::Group(inner) => is_nullable(inner),
        Node::Quantified { min, inner, .. } => *min == 0 || is_nullable(inner),
        Node::Concat(items) => items.iter().all(is_nullable),
        Node::Alt(branches) => branches.iter().any(is_nullable),
    }
}

fn unbounded_atom_charset(node: &Node) -> Option<CharSet> {
    let mut cur = unwrap_group(node);
    if let Node::Quantified {
        inner, max: None, ..
    } = cur
    {
        let inner_unwrapped = unwrap_group(inner);
        return match inner_unwrapped {
            Node::Atom(s) => Some(s.clone()),
            _ => Some(first_charset(inner_unwrapped)),
        };
    }
    if let Node::Group(inner) = cur {
        cur = unwrap_group(inner);
        if let Node::Quantified {
            inner, max: None, ..
        } = cur
        {
            return Some(first_charset(inner));
        }
    }
    None
}
