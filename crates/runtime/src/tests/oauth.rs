use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    credentials_path, load_oauth_credentials, save_oauth_credentials, OAuthConfig,
    OAuthRefreshRequest, OAuthTokenSet,
};

fn sample_config() -> OAuthConfig {
    OAuthConfig {
        client_id: "runtime-client".to_string(),
        authorize_url: "https://console.test/oauth/authorize".to_string(),
        token_url: "https://console.test/oauth/token".to_string(),
        callback_port: Some(4545),
        manual_redirect_url: Some("https://console.test/oauth/callback".to_string()),
        scopes: vec!["org:read".to_string(), "user:write".to_string()],
    }
}

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    crate::test_env_lock()
}

fn temp_config_home() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "runtime-oauth-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ))
}

#[test]
fn builds_refresh_form_request() {
    let config = sample_config();
    let refresh = OAuthRefreshRequest::from_config(&config, "refresh-token", None);
    assert_eq!(
        refresh.form_params().get("scope").map(String::as_str),
        Some("org:read user:write")
    );
}

#[test]
fn oauth_credentials_round_trip_preserves_other_fields() {
    let _guard = env_lock();
    let config_home = temp_config_home();
    std::env::set_var("CLAUDE_CONFIG_HOME", &config_home);
    let path = credentials_path().expect("credentials path");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
    std::fs::write(&path, "{\"other\":\"value\"}\n").expect("seed credentials");

    let token_set = OAuthTokenSet {
        access_token: "access-token".to_string(),
        refresh_token: Some("refresh-token".to_string()),
        expires_at: Some(123),
        scopes: vec!["scope:a".to_string()],
    };
    save_oauth_credentials(&token_set).expect("save credentials");
    assert_eq!(
        load_oauth_credentials().expect("load credentials"),
        Some(token_set)
    );
    let saved = std::fs::read_to_string(&path).expect("read saved file");
    assert!(saved.contains("\"other\": \"value\""));
    assert!(saved.contains("\"oauth\""));

    std::env::remove_var("CLAUDE_CONFIG_HOME");
    std::fs::remove_dir_all(config_home).expect("cleanup temp dir");
}
