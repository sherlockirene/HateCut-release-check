#[test]
fn only_access_errors_try_login() {
    for status in [401, 403, 404] {
        assert!(super::github::needs_login(status));
    }
    for status in [0, 200, 302, 429, 500] {
        assert!(!super::github::needs_login(status));
    }
}
