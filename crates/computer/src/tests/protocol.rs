use super::*;

#[test]
fn reads_every_operation_in_camel_case() {
    let ping = parse_request(r#"{"id":1,"op":"ping"}"#).unwrap();
    assert_eq!(ping, Request { id: 1, op: Op::Ping });

    let snapshot =
        parse_request(r#"{"id":2,"op":"snapshot","hwnd":42,"filter":"all","maxChars":900,"ref":7}"#)
            .unwrap();
    assert_eq!(
        snapshot.op,
        Op::Snapshot {
            hwnd: 42,
            filter: Some(Filter::All),
            max_chars: Some(900),
            reference: Some(7),
        }
    );

    let shot = parse_request(
        r#"{"id":3,"op":"screenshot","hwnd":42,"maxLongEdge":800,"region":{"x":0,"y":500,"width":500,"height":500}}"#,
    )
    .unwrap();
    assert_eq!(
        shot.op,
        Op::Screenshot {
            hwnd: 42,
            max_long_edge: Some(800),
            region: Some(Region {
                x: 0,
                y: 500,
                width: 500,
                height: 500
            }),
        }
    );

    let find = parse_request(r#"{"id":4,"op":"find","hwnd":42,"query":"保存"}"#).unwrap();
    assert_eq!(
        find.op,
        Op::Find {
            hwnd: 42,
            query: "保存".into(),
            limit: None
        }
    );

    let act = parse_request(
        r#"{"id":5,"op":"act","hwnd":42,"ref":7,"expectedName":"保存","snapshotSeq":2,"action":"invoke"}"#,
    )
    .unwrap();
    assert_eq!(
        act.op,
        Op::Act {
            hwnd: 42,
            reference: 7,
            expected_name: "保存".into(),
            snapshot_seq: 2,
            action: ActionKind::Invoke,
            value: None,
        }
    );
    let set_value = parse_request(
        r#"{"id":6,"op":"act","hwnd":42,"ref":8,"expectedName":"标题","snapshotSeq":3,"action":"set_value","value":"新标题"}"#,
    )
    .unwrap();
    assert_eq!(
        set_value.op,
        Op::Act {
            hwnd: 42,
            reference: 8,
            expected_name: "标题".into(),
            snapshot_seq: 3,
            action: ActionKind::SetValue,
            value: Some("新标题".into()),
        }
    );
}

#[test]
fn malformed_requests_keep_their_id_and_unknown_fields_are_refused() {
    assert_eq!(parse_request(r#"{"id":9,"op":"click","hwnd":1}"#).unwrap_err().0, 9);
    // An action smuggled into a read operation is not silently ignored.
    assert_eq!(
        parse_request(r#"{"id":5,"op":"snapshot","hwnd":1,"setValue":"x"}"#)
            .unwrap_err()
            .0,
        5
    );
    assert_eq!(parse_request("not json").unwrap_err().0, 0);
}

#[test]
fn responses_carry_either_a_result_or_an_error() {
    let ok = serde_json::to_value(Response::ok(1, serde_json::json!({"pong": true}))).unwrap();
    assert_eq!(ok, serde_json::json!({"id": 1, "ok": true, "result": {"pong": true}}));
    let error = serde_json::to_value(Response::error(2, "WINDOW_GONE", "gone")).unwrap();
    assert_eq!(
        error,
        serde_json::json!({"id": 2, "ok": false, "error": {"code": "WINDOW_GONE", "message": "gone"}})
    );
}

#[test]
fn navigation_is_element_scoped_not_global_input() {
    for action in ["select", "expand", "collapse", "scroll_up", "scroll_down", "send_keys", "move_mouse"] {
        let request = serde_json::json!({"id":1,"op":"act","hwnd":42,"ref":3,
            "expectedName":"Items","snapshotSeq":2,"action":action});
        assert_eq!(parse_request(&request.to_string()).is_ok(), !matches!(action, "send_keys" | "move_mouse"));
    }
}
