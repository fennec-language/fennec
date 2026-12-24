//! Methods other languages have, as `items.isEmpty()` and `name.contains("a")`, with what Fennec
//! writes for each.

use crate::types::Type;

/// What to write for `method`, which a value of type `ty` doesn't have, or `None` when it's no
/// other language's name for something Fennec does another way.
pub(crate) fn method_help(ty: &Type, method: &str) -> Option<String> {
    let text = matches!(ty, Type::Str | Type::LiteralStr);
    let holds = text || ty.is_collection();
    let help = match method {
        "is_empty" | "isEmpty" | "empty" if holds => "write `len(x) == 0`",
        "contains" | "includes" | "has" | "has_key" | "contains_key" | "containsKey" if holds => {
            "write `item in x`"
        }
        "len" | "sum" | "max" | "min" | "any" | "all" | "sorted" | "reversed" | "enumerate" | "zip"
        | "repr"
            if holds =>
        {
            return Some(format!("write `{method}(x)`"));
        }
        "to_string" | "toString" | "to_str" | "to_owned" | "as_str" | "into" if text => {
            "it's text already: take it out"
        }
        "to_string" | "toString" | "to_str" => "write `str(x)`",
        "toFixed" => "write `f\"{x:.2f}\"`",
        "iter" | "into_iter" | "iter_mut" | "collect" | "to_list" | "toList" | "to_vec" | "toArray"
            if holds =>
        {
            "take it out: a value is looped over as it is, and `for ref item in items:` changes each"
        }
        _ if text => return text_help(method).map(str::to_owned),
        _ => return collection_help(ty, method).map(str::to_owned),
    };
    Some(help.to_owned())
}

/// `method_help`, for text.
fn text_help(method: &str) -> Option<&'static str> {
    Some(match method {
        "chars" | "characters" => {
            "text is looped over a character at a time, as `for letter in name:`, and `list(name)` holds them"
        }
        "charAt" | "char_at" | "first" => "write `name[0]`",
        "slice" | "substring" | "substr" => "write `name[0:3]`, from the first up to, not with, the last",
        "indexOf" | "index_of" => "use `find`, which gives `None` when it isn't there",
        "replaceAll" | "replace_all" => "use `replace`, which changes every one",
        "split_whitespace" => "use `split()`",
        "push_str" | "push" | "append" | "concat" => "write `name += \"more\"`, where `name` is `mut`",
        "reverse" => "write `reversed(name)`",
        "last" => "write `name[-1]`",
        _ => return None,
    })
}

/// `method_help`, for a list, a dict or a set.
fn collection_help(ty: &Type, method: &str) -> Option<&'static str> {
    Some(match (ty, method) {
        (Type::List(_) | Type::Set(_), "map") => "write `[x + 1 for x in items]`",
        (Type::List(_) | Type::Set(_), "filter") => "write `[x for x in items if x > 1]`",
        (Type::List(_) | Type::Set(_), "forEach" | "for_each" | "each" | "reduce" | "fold") => {
            "write a loop, `for x in items:`"
        }
        (Type::List(_), "slice") => "write `items[0:3]`, from the first up to, not with, the last",
        (Type::List(_), "indexOf" | "index_of" | "find" | "position") => {
            "use `index`, which gives `None` when it isn't there"
        }
        (Type::List(_), "first" | "front") => "write `items[0]`",
        (Type::List(_), "last" | "back" | "peek") => "write `items[-1]`",
        (Type::List(_), "join") => "it's called on what goes between: `\", \".join(names)`",
        (Type::List(_), "push_back" | "add_last") => "use `append`",
        (Type::List(_), "unshift" | "push_front" | "prepend") => "write `items.insert(0, item)`",
        (Type::List(_), "shift" | "pop_front" | "popleft") => {
            "write `items.pop(0)`, or use a `Deque` from `std.collections`, which takes from its front quickly"
        }
        (Type::List(_), "concat") => "write `left + right`, or `left.extend(right)` to change `left`",
        (Type::Dict(..), "insert" | "put" | "set") => "a key goes in with its value, as `ages[key] = value`",
        (Type::Dict(..), "entry") => {
            "`ages.setdefault(key, 0)` puts one in where there's none, and `ages[key] += 1` changes it"
        }
        (Type::Dict(..), "iteritems" | "entries") => "use `items()`",
        (Type::Dict(..), "delete" | "erase") => {
            "a dict takes a key out with `pop(key)`, which gives `None` when it isn't there"
        }
        (Type::Set(_), "insert") => "use `add`",
        (Type::List(_) | Type::Set(_), "delete" | "erase") => {
            "use `remove`, or `discard` where it may not be there"
        }
        _ => return None,
    })
}
