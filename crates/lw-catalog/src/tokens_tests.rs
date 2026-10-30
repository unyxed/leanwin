use super::*;

fn tokens() -> Tokens {
    Tokens::new()
        .with("LOCALAPPDATA", "C:\\Users\\testuser\\AppData\\Local")
        .with("userprofile", "C:\\Users\\testuser\\")
}

#[test]
fn a_leading_token_is_replaced_by_the_supplied_folder() {
    assert_eq!(
        tokens().expand("%LOCALAPPDATA%\\Temp").unwrap(),
        "C:\\Users\\testuser\\AppData\\Local\\Temp"
    );
}

#[test]
fn token_names_and_folders_are_normalized() {
    assert_eq!(
        tokens().expand("%UserProfile%\\.cargo").unwrap(),
        "C:\\Users\\testuser\\.cargo"
    );
}

#[test]
fn a_token_with_no_folder_is_an_error_not_the_process_environment() {
    assert_eq!(
        tokens().expand("%APPDATA%\\x"),
        Err(TokenError::Unresolved("APPDATA".into()))
    );
}

#[test]
fn unknown_tokens_and_missing_tokens_are_errors() {
    assert_eq!(
        tokens().expand("%PATH%\\x"),
        Err(TokenError::UnknownToken("PATH".into()))
    );
    assert!(matches!(
        tokens().expand("C:\\Users\\x"),
        Err(TokenError::NoLeadingToken(_))
    ));
    assert!(matches!(
        tokens().expand("%LOCALAPPDATA"),
        Err(TokenError::NoLeadingToken(_))
    ));
}

#[test]
fn a_second_percent_sign_is_refused() {
    assert!(matches!(
        tokens().expand("%LOCALAPPDATA%\\%APPDATA%"),
        Err(TokenError::StrayPercent(_))
    ));
}

#[test]
fn names_that_no_root_can_use_are_ignored() {
    let t = Tokens::new().with("HOME", "C:\\x");
    assert!(matches!(
        t.expand("%HOME%\\a"),
        Err(TokenError::UnknownToken(_))
    ));
}

#[test]
fn every_error_has_a_message() {
    for e in [
        TokenError::NoLeadingToken("r".into()),
        TokenError::UnknownToken("t".into()),
        TokenError::Unresolved("t".into()),
        TokenError::StrayPercent("r".into()),
    ] {
        assert_ne!(e.to_string(), "");
    }
}
