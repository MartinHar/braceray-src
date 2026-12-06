use super::*;
use crate::index::{IndexOptions, build_bytes};
use crate::table::{Discovery, SortOrder, discover_columns, sort_rows};
use proptest::prelude::*;

fn index_with(bytes: &[u8], budget: u64, json_lines: bool) -> crate::Index {
    let o = IndexOptions {
        memory_budget: budget,
        json_lines,
        ..IndexOptions::default()
    };
    build_bytes(bytes, &o, &CancelToken::new(), &Progress::default()).unwrap()
}

struct Run<'a> {
    nested: Nested,
    rows: Rows<'a>,
    options: CsvOptions,
    json_lines: bool,
}

impl Default for Run<'_> {
    fn default() -> Self {
        Self {
            nested: Nested::Json,
            rows: Rows::All,
            options: CsvOptions::default(),
            json_lines: false,
        }
    }
}

/// CSV of `bytes` with every discovered column, under a full and an adaptive index (they
/// must agree).
fn csv(bytes: &[u8], run: &Run<'_>) -> (Vec<u8>, CsvSummary) {
    let mut results = [0, 1].map(|budget| {
        let index = index_with(bytes, budget, run.json_lines);
        let nav = Navigator::new(bytes, &index);
        let array = nav.root_container().unwrap();
        let (c, p) = (CancelToken::new(), Progress::default());
        let table = discover_columns(&nav, &array, Discovery::Full, &c, &p).unwrap();
        let mut cols = CsvColumn::from_table(&table, &table.display_order());
        if run.nested == Nested::Flatten {
            cols = flatten_columns(&nav, &array, cols, Discovery::Full, &c, &p).unwrap();
        }
        let mut out = Vec::new();
        let sum = write_csv(
            &nav,
            &array,
            &cols,
            run.rows,
            &run.options,
            &mut out,
            "o.csv".as_ref(),
            &c,
            &p,
        )
        .unwrap();
        (out, sum)
    });
    assert_eq!(results[0], results[1], "full vs adaptive index");
    std::mem::take(&mut results[0])
}

/// Parses CSV with the `csv` crate (the oracle): the header and the records.
fn parse(out: &[u8], delimiter: u8) -> (Vec<String>, Vec<Vec<String>>) {
    let body = out.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(out);
    let mut r = ::csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(false)
        .from_reader(body);
    let header = r.headers().unwrap().iter().map(str::to_owned).collect();
    let rows = r
        .records()
        .map(|rec| rec.unwrap().iter().map(str::to_owned).collect())
        .collect();
    (header, rows)
}

const ORDERS: &str = r#"[
  {"id": 1, "customer": {"name": "Ann", "email": "ann@x.am"}, "note": "Line 1\nLine 2", "total": 12.5},
  {"id": 2, "customer": {"name": "Գոհար \"Gohar\"", "email": null}, "note": "a, b; c", "items": [1, 2]},
  {"id": 3, "customer": null, "note": "=SUM(A1)", "total": -3, "ok": true}
]"#;

#[test]
fn orders_round_trip_through_a_csv_parser() {
    let (out, sum) = csv(ORDERS.as_bytes(), &Run::default());
    assert!(out.starts_with(b"\xEF\xBB\xBF"), "BOM on by default");
    assert!(out.ends_with(b"\r\n"), "CRLF by default");
    assert_eq!((sum.rows, sum.columns, sum.skipped), (3, 6, 0));
    let (header, rows) = parse(&out, b',');
    assert_eq!(header, ["id", "customer", "note", "total", "items", "ok"]);
    assert_eq!(
        rows,
        [
            vec![
                "1",
                r#"{"name":"Ann","email":"ann@x.am"}"#,
                "Line 1\nLine 2",
                "12.5",
                "",
                ""
            ],
            vec![
                "2",
                r#"{"name":"Գոհար \"Gohar\"","email":null}"#,
                "a, b; c",
                "",
                "[1,2]",
                ""
            ],
            vec!["3", "", "'=SUM(A1)", "-3", "", "true"],
        ]
    );
}

#[test]
fn flattened_columns_and_options() {
    let run = Run {
        nested: Nested::Flatten,
        options: CsvOptions {
            delimiter: b';',
            crlf: false,
            bom: false,
            null_text: "NULL".to_owned(),
            protect_formulas: false,
        },
        ..Run::default()
    };
    let (out, _) = csv(ORDERS.as_bytes(), &run);
    assert!(!out.starts_with(b"\xEF") && !out.contains(&b'\r'));
    let (header, rows) = parse(&out, b';');
    assert_eq!(
        header,
        [
            "id",
            "customer.name",
            "customer.email",
            "note",
            "total",
            "items",
            "ok"
        ]
    );
    assert_eq!(rows[0][1..3], ["Ann", "ann@x.am"]);
    assert_eq!(rows[1][1..3], ["Գոհար \"Gohar\"", "NULL"]);
    // customer is null in row 3: no "customer" column is kept for it, the cells are empty.
    assert_eq!(rows[2][1..4], ["", "", "=SUM(A1)"]);
}

#[test]
fn a_column_with_objects_and_other_values_keeps_both() {
    let bytes = br#"[{"a": {"x": 1}}, {"a": "text"}]"#;
    let (out, _) = csv(
        bytes,
        &Run {
            nested: Nested::Flatten,
            ..Run::default()
        },
    );
    let (header, rows) = parse(&out, b',');
    assert_eq!(header, ["a", "a.x"]);
    assert_eq!(rows, [vec![r#"{"x":1}"#, "1"], vec!["text", ""]]);
}

#[test]
fn rows_in_table_order() {
    let bytes = br#"[{"p": 3}, {"p": 1}, {"p": 2}, 9]"#;
    let index = index_with(bytes, 0, false);
    let nav = Navigator::new(bytes, &index);
    let array = nav.root_container().unwrap();
    let (c, p) = (CancelToken::new(), Progress::default());
    let table = discover_columns(&nav, &array, Discovery::Full, &c, &p).unwrap();
    let order: Vec<u64> = sort_rows(&nav, &array, &table, 0, SortOrder::Ascending, &c, &p)
        .unwrap()
        .into_iter()
        .map(u64::from)
        .collect();
    // Without the "(value)" column the 9 is skipped; with it, it is a row.
    for (ids, want) in [
        (vec![0], "p\n1\n2\n3\n"),
        (vec![0, 1], "p,(value)\n1,\n2,\n3,\n,9\n"),
    ] {
        let cols = CsvColumn::from_table(&table, &ids);
        let opts = CsvOptions {
            crlf: false,
            bom: false,
            ..CsvOptions::default()
        };
        let mut out = Vec::new();
        write_csv(
            &nav,
            &array,
            &cols,
            Rows::Indices(&order),
            &opts,
            &mut out,
            "o.csv".as_ref(),
            &c,
            &p,
        )
        .unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), want);
    }
}

#[test]
fn json_lines_skip_invalid_records() {
    let bytes = b"{\"a\": 1}\nnot json\n{\"a\": 2, \"b\": \"x\"}\n";
    let run = Run {
        json_lines: true,
        options: CsvOptions {
            crlf: false,
            bom: false,
            ..CsvOptions::default()
        },
        ..Run::default()
    };
    let (out, sum) = csv(bytes, &run);
    assert_eq!(String::from_utf8(out).unwrap(), "a,b\n1,\n2,x\n");
    assert_eq!((sum.rows, sum.skipped), (2, 1));
    // In a given order too.
    let (out, _) = csv(
        bytes,
        &Run {
            rows: Rows::Indices(&[2, 1, 0]),
            ..run
        },
    );
    assert_eq!(String::from_utf8(out).unwrap(), "a,b\n2,x\n1,\n");
}

#[test]
fn tokens_that_only_look_like_numbers_are_guarded_text() {
    // An invalid file (opened anyway): a container ends at the first error, so the
    // scalar is cut there; what is left and isn't a valid literal is guarded text.
    for (token, want) in [
        ("-2+cmd|A0", "-2"),
        ("tru=1", "tru"),
        ("nul@x", "nul"),
        ("-", "'-"),
        ("-1.5e3", "-1.5e3"),
    ] {
        let doc = format!("[{{\"k\": {token}}}]");
        let bytes = doc.as_bytes();
        let index = index_with(bytes, 0, false);
        let nav = Navigator::new(bytes, &index);
        let array = nav.root_container().unwrap();
        let cols = vec![CsvColumn {
            key: CsvKey::Member(b"k"[..].into()),
            name: "k".to_owned(),
        }];
        let mut out = Vec::new();
        write_csv(
            &nav,
            &array,
            &cols,
            Rows::All,
            &CsvOptions::default(),
            &mut out,
            "o.csv".as_ref(),
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap();
        let (_, rows) = parse(&out, b',');
        assert_eq!(rows, [vec![want]], "{token}");
    }
}

#[test]
fn excel_limit_and_cancel() {
    let big = CsvSummary {
        rows: EXCEL_MAX_ROWS,
        ..CsvSummary::default()
    };
    assert!(big.exceeds_excel());
    let fits = CsvSummary {
        rows: EXCEL_MAX_ROWS - 1,
        ..CsvSummary::default()
    };
    assert!(!fits.exceeds_excel());

    let mut doc = String::from("[");
    for i in 0..5000 {
        doc.push_str(&format!("{}{{\"i\": {i}}}", if i > 0 { "," } else { "" }));
    }
    doc.push(']');
    let index = index_with(doc.as_bytes(), 0, false);
    let nav = Navigator::new(doc.as_bytes(), &index);
    let array = nav.root_container().unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let cols = vec![CsvColumn {
        key: CsvKey::Member(b"i"[..].into()),
        name: "i".to_owned(),
    }];
    let r = write_csv(
        &nav,
        &array,
        &cols,
        Rows::All,
        &CsvOptions::default(),
        &mut Vec::new(),
        "o.csv".as_ref(),
        &cancel,
        &Progress::default(),
    );
    assert!(matches!(r, Err(Error::Cancelled)));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Any strings, any delimiter and line ending: the `csv` crate reads back exactly the
    /// strings (formula protection off), or the strings with `'` before a formula start.
    #[test]
    fn strings_round_trip(
        values in prop::collection::vec(
            prop::collection::vec(prop::option::of("[a-z=+@\\-\t\r\n\",; \"'é😀\\\\]{0,12}"), 3),
            1..20,
        ),
        delimiter in prop::sample::select(vec![b',', b';', b'\t']),
        crlf in any::<bool>(),
        protect in any::<bool>(),
    ) {
        let mut doc = String::from("[");
        for (i, row) in values.iter().enumerate() {
            if i > 0 {
                doc.push(',');
            }
            doc.push('{');
            let mut first = true;
            for (k, v) in row.iter().enumerate() {
                if let Some(v) = v {
                    if !first {
                        doc.push(',');
                    }
                    first = false;
                    doc.push_str(&format!("\"k{k}\": {}", serde_json::to_string(v).unwrap()));
                }
            }
            doc.push('}');
        }
        doc.push(']');
        let index = index_with(doc.as_bytes(), 0, false);
        let nav = Navigator::new(doc.as_bytes(), &index);
        let array = nav.root_container().unwrap();
        let cols: Vec<CsvColumn> = (0..3)
            .map(|k| CsvColumn {
                key: CsvKey::Member(format!("k{k}").into_bytes().into()),
                name: format!("k{k}"),
            })
            .collect();
        let opts = CsvOptions { delimiter, crlf, protect_formulas: protect, ..CsvOptions::default() };
        let mut out = Vec::new();
        write_csv(&nav, &array, &cols, Rows::All, &opts, &mut out, "o.csv".as_ref(),
                  &CancelToken::new(), &Progress::default()).unwrap();
        let (header, rows) = parse(&out, delimiter);
        prop_assert_eq!(header, vec!["k0", "k1", "k2"]);
        prop_assert_eq!(rows.len(), values.len());
        for (got, want) in rows.iter().zip(&values) {
            for (g, w) in got.iter().zip(want) {
                let w = w.clone().unwrap_or_default();
                let formula = w.starts_with(['=', '+', '-', '@', '\t', '\r']);
                let w = if protect && formula { format!("'{w}") } else { w };
                prop_assert_eq!(g, &w);
            }
        }
    }
}
