use super::parse;
use crate::error::Error;
use crate::jsonpath::ast::{Expr, Selector};

/// (message, 0-based character position) of a parse error.
fn fail(q: &str) -> (String, usize) {
    match parse(q) {
        Err(Error::JsonPath { message, position }) => (message, position),
        Err(e) => panic!("{q}: unexpected error {e}"),
        Ok(_) => panic!("{q}: should not parse"),
    }
}

#[test]
fn examples_from_the_step_table_parse() {
    for q in [
        "$",
        "$.store.book",
        "$['store']['book']",
        r#"$["weird key"]"#,
        "$.store.*",
        "$.items[*]",
        "$.items[0]",
        "$.items[-1]",
        "$.items[0:10]",
        "$.items[::2]",
        "$.items[-5:]",
        "$.items[0,3,7]",
        "$['a','b']",
        "$..price",
        "$..[0]",
        "$..*",
        "$.items[?@.price > 10]",
        "$.items[?@.email]",
        "$.items[?@.tags[0] == 'vip']",
        "$.items[?@.a && (@.b || !@.c)]",
        "$.items[?length(@.tags) > 2]",
        r"$.items[?match(@.email, '.*@example\\.com')]",
        "$.items[?search(@.name, 'an')]",
        "$.items[?count(@.tags[*]) == 1]",
        "$.items[?value(@..id) == 3]",
        "$[?@.a == true || @.b != null && @.c >= -1.5e3]",
    ] {
        assert!(parse(q).is_ok(), "{q}: {:?}", parse(q).err());
    }
}

#[test]
fn structure() {
    let q = parse("$..a[1:3, 'b', ?@.x]").unwrap();
    assert!(q.absolute);
    assert_eq!(q.segments.len(), 2);
    assert!(!q.segments[0].descendant || q.segments[0].selectors.len() == 1);
    let s = &q.segments[1];
    assert!(!s.descendant);
    assert!(matches!(
        s.selectors[..],
        [Selector::Slice(_), Selector::Name(_), Selector::Filter(_)]
    ));
    let Selector::Filter(e) = &s.selectors[2] else {
        unreachable!()
    };
    assert!(matches!(**e, Expr::Exists(_)));
}

#[test]
fn string_escapes_decode() {
    let q = parse(r#"$['a\'b', "c\"d", 'éé😀\n']"#).unwrap();
    let names: Vec<&str> = q.segments[0]
        .selectors
        .iter()
        .map(|s| match s {
            Selector::Name(n) => n.text.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(names, ["a'b", "c\"d", "éé😀\n"]);
}

#[test]
fn errors_point_at_the_problem() {
    let cases: &[(&str, &str, usize)] = &[
        (
            "",
            "Expected '$' at the start of the query, found the end of the query",
            0,
        ),
        (
            "a.b",
            "Expected '$' at the start of the query, found 'a'",
            0,
        ),
        (" $.a", "Remove the space before '$'", 0),
        ("$.a ", "Remove the space at the end of the query", 3),
        (
            "$.a[1",
            "Expected ',' or ']', found the end of the query",
            5,
        ),
        (
            "$.",
            "Expected a name or '*' after '.', found the end of the query",
            2,
        ),
        ("$. a", "Expected a name or '*' after '.', found a space", 2),
        (
            "$..",
            "Expected a name, '*' or '[' after '..', found the end of the query",
            3,
        ),
        (
            "$.a]",
            "Expected '.', '..' or '[' to start a segment, found ']'",
            3,
        ),
        ("$[01]", "An index can't have leading zeros or be -0", 2),
        ("$[-0]", "An index can't have leading zeros or be -0", 2),
        (
            "$[9007199254740992]",
            "The index is too large (at most 2^53 − 1)",
            2,
        ),
        ("$['abc]", "The string isn't closed: add '", 7),
        (r"$['a\x']", "Invalid escape in the string", 4),
        ("$[?@.a = 1]", "Expected ',' or ']', found '='", 7),
        (
            "$[?@.a == ]",
            "Expected a query (@… or $…), a literal or a function, found ']'",
            10,
        ),
        ("$[?(@.a]", "Expected ')', found ']'", 7),
        (
            "$[?1]",
            "A literal alone isn't a test; compare it, like @.a == 1",
            3,
        ),
        (
            "$[?foo(@)]",
            "Unknown function 'foo' (use length, count, match, search or value)",
            3,
        ),
        (
            "$[?price > 1]",
            "Unknown name 'price' (did you mean @.price?)",
            3,
        ),
        ("$[?length (@)]", "Expected '(' right after length", 9),
        (
            "$[?length(@)]",
            "length() gives a value; compare it, like length(…) > 1",
            3,
        ),
        (
            "$[?match(@, 'a') == true]",
            "match() gives true or false; use it without a comparison",
            3,
        ),
        (
            "$[?count(1) > 0]",
            "count() takes a query, like count(@.items[*])",
            9,
        ),
        (
            "$[?length(@.*) > 0]",
            "length() takes a value: a literal, a single-value query like @.name, or length / count / value",
            10,
        ),
        (
            "$[?@.* == 1]",
            "Only a single-value query (like @.price or @[0]) can be compared; wildcards, slices, filters and '..' select many",
            3,
        ),
        (
            "$[?!@.a == 1]",
            "Put the comparison in parentheses to negate it: !(… == …)",
            7,
        ),
        (
            "$[?value(@.a, @.b) == 1]",
            "value() takes 1 argument, not 2",
            3,
        ),
    ];
    for &(q, msg, pos) in cases {
        assert_eq!(fail(q), (msg.to_owned(), pos), "{q}");
    }
}

#[test]
fn positions_count_characters() {
    // 'é' is two bytes: the error after it is at character 5, byte 6.
    assert_eq!(
        fail("$['é'"),
        (
            "Expected ',' or ']', found the end of the query".to_owned(),
            5
        )
    );
    let e = parse("$['é'").unwrap_err();
    assert_eq!(
        e.to_string(),
        "Expected ',' or ']', found the end of the query (at position 6)"
    );
}

#[test]
fn nesting_is_limited() {
    let deep = format!("$[?{}@.a{}]", "(".repeat(100), ")".repeat(100));
    let (msg, _) = fail(&deep);
    assert!(msg.contains("nested too deeply"), "{msg}");
    let ok = format!("$[?{}@.a{}]", "(".repeat(40), ")".repeat(40));
    assert!(parse(&ok).is_ok());
}

#[test]
fn segment_count_is_limited() {
    assert!(parse(&format!("${}", ".a".repeat(63))).is_ok());
    let (msg, pos) = fail(&format!("${}", ".a".repeat(64)));
    assert_eq!((msg.as_str(), pos), ("Too many segments (at most 63)", 0));
}

#[test]
fn garbage_never_panics() {
    for q in [
        "$[",
        "$[?",
        "$[?(",
        "$[?@[",
        "$[?match(",
        "$['\\u",
        "$['\\ud800",
        "$['\\ud800\\u0041']",
        "$[?@.a==\"\\",
        "$[1:2:",
        "$[::-",
        "$[?!",
        "$[?length()]",
        "$.€",
        "$\u{0}",
        "$[?@<<1]",
    ] {
        let _ = parse(q);
    }
}
