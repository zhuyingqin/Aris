use super::*;

#[test]
fn the_specs_include_read_tools_and_one_explicit_action_tool() {
    let specs = tool_specs();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
    assert_eq!(names, TOOL_NAMES.to_vec());
    for spec in &specs {
        assert_eq!(spec.required_permission, PermissionMode::ReadOnly, "{}", spec.name);
        assert_eq!(spec.input_schema["additionalProperties"], json!(false), "{}", spec.name);
        assert!(is_computer_tool(spec.name));
    }
    assert!(!is_computer_tool("bash"));
    assert!(names.contains(&ACT));
    let spec = specs.iter().find(|s| s.name == ACT).unwrap();
    let actions = spec.input_schema["properties"]["action"]["enum"].as_array().unwrap();
    for name in ["click", "select", "expand", "collapse", "scroll_up", "scroll_down", "set_value"] {
        assert!(actions.contains(&json!(name)));
    }
    // Actions are explicit and scoped to UIA, not generic click/type tools.
    assert!(!names.iter().any(|name| *name == "computer_click"));
    assert!(!names.iter().any(|name| *name == "computer_type"));
}

#[test]
fn element_refs_accept_numbers_and_e_prefixed_strings() {
    assert_eq!(element_ref(&json!(12)), Some(12));
    assert_eq!(element_ref(&json!("e12")), Some(12));
    assert_eq!(element_ref(&json!(" 7 ")), Some(7));
    assert_eq!(element_ref(&json!("button")), None);
    assert_eq!(element_ref(&Value::Null), None);
}

#[test]
fn errors_tell_the_model_what_to_do_next() {
    let denied = CuError::new("ACCESS_DENIED", "no").into_tool_error().to_string();
    assert!(denied.contains("ACCESS_DENIED") && denied.contains("any other tool"), "{denied}");
    let not_granted = CuError::new("NOT_GRANTED", "x").into_tool_error().to_string();
    assert!(not_granted.contains("computer_request_access"), "{not_granted}");
    let timeout = CuError::new("HELPER_TIMEOUT", "slow").into_tool_error().to_string();
    assert!(timeout.contains("element numbers are invalid"), "{timeout}");
    let action = CuError::new("ACTION_NOT_GRANTED", "no").into_tool_error().to_string();
    assert!(action.contains("intent=control"), "{action}");
}

#[test]
fn only_chat_windows_could_answer_and_unknown_requests_are_refused() {
    // The registry starts empty: an answer to a request nobody is waiting
    // for is an error, never a silent grant.
    assert!(pending_waiting_for("nobody").is_empty());
    assert!(is_chat_window("main") && is_chat_window("chat-companion"));
    for label in ["computer-control-indicator-0", "computer-control-indicator-border", "plugin-page", ""] {
        assert!(!is_chat_window(label), "{label}");
    }
}

#[test]
fn waiting_cards_are_kept_apart_by_session_even_with_the_same_tool_use_id() {
    let (first, second) = ("cu-test-session-a", "cu-test-session-b");
    let mut senders = Vec::new();
    for session in [first, second] {
        let (sender, receiver) = mpsc::channel();
        senders.push(receiver);
        pending_access().lock().unwrap().insert(
            pending_key(session, "call_0"),
            PendingAccess { payload: json!({ "sessionId": session, "toolUseId": "call_0" }), sender },
        );
    }
    assert_eq!(pending_waiting_for(first), vec![json!({ "sessionId": first, "toolUseId": "call_0" })]);
    assert_eq!(pending_waiting_for(second), vec![json!({ "sessionId": second, "toolUseId": "call_0" })]);
    // An answer is looked up by both ids, so it reaches only its own card.
    let mut pending = pending_access().lock().unwrap();
    assert!(pending.remove(&pending_key(first, "call_0")).is_some());
    assert!(pending.contains_key(&pending_key(second, "call_0")));
    pending.remove(&pending_key(second, "call_0"));
}

fn granted(title: &str) -> Grant {
    Grant { hwnd: 42, pid: 7, exe: "notepad.exe".into(), title: title.into(), can_act: false }
}

#[test]
fn control_capability_stays_attached_to_the_window_grant() {
    let mut grant = granted("draft.txt - 记事本");
    grant.can_act = true;
    let renamed = json!({ "pid": 7, "exe": "notepad.exe", "tier": "requires_grant", "title": "*draft.txt - 记事本" });
    let GrantCheck::Keep(updated) = check_grant(&grant, &renamed) else { panic!("grant ended") };
    assert!(updated.can_act);
}

#[test]
fn a_new_title_is_followed_except_where_it_means_other_content() {
    let grant = granted("draft.txt - 记事本");
    let same = json!({ "pid": 7, "exe": "notepad.exe", "tier": "requires_grant", "title": "draft.txt - 记事本" });
    assert_eq!(check_grant(&grant, &same), GrantCheck::Keep(grant.clone()));
    // An ordinary app: the indicator and result headers show the new title.
    let renamed = json!({ "pid": 7, "exe": "notepad.exe", "tier": "requires_grant", "title": "*draft.txt - 记事本" });
    assert_eq!(check_grant(&grant, &renamed), GrantCheck::Keep(granted("*draft.txt - 记事本")));
    // A browser, terminal or IDE that changed title switched tab or document:
    // the grant ends, and the new title is not passed on.
    let browser = Grant { exe: "chrome.exe".into(), ..granted("Paper - Chrome") };
    let switched = json!({ "pid": 7, "exe": "chrome.exe", "tier": "read_only", "title": "Inbox - Mail - Chrome" });
    match check_grant(&browser, &switched) {
        GrantCheck::End(error) => {
            assert_eq!(error.code, "WINDOW_CHANGED");
            assert!(!error.message.contains("Inbox"), "{}", error.message);
        }
        kept => panic!("{kept:?}"),
    }
}

#[test]
fn another_program_or_a_protected_window_ends_the_grant() {
    let grant = granted("draft.txt - 记事本");
    for current in [
        json!({ "pid": 8, "exe": "notepad.exe", "tier": "requires_grant", "title": "draft.txt - 记事本" }),
        json!({ "pid": 7, "exe": "applicationframehost.exe", "tier": "protected", "title": null }),
        json!({ "pid": 7, "exe": "notepad.exe", "tier": "protected", "title": null }),
    ] {
        match check_grant(&grant, &current) {
            GrantCheck::End(error) => assert_eq!(error.code, "WINDOW_CHANGED", "{current}"),
            kept => panic!("{current}: {kept:?}"),
        }
    }
}
