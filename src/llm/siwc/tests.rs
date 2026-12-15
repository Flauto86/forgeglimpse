use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::collections::HashMap;

const REDIRECT: &str = "http://127.0.0.1:17862/auth/callback";

fn params(redirect: &str, old: Option<&Value>) -> Result<HashMap<String, String>> {
    let url = authorize(
        redirect,
        "state",
        "nonce",
        "challenge",
        "urn:uuid:dc49e1b1-155e-4fb2-85bc-b33ce51f4987",
        old,
    )?;
    let url = Url::parse(&url)?;
    assert_eq!(url.origin().ascii_serialization(), ISSUER);
    assert_eq!(url.path(), "/api/accounts/authorize");
    Ok(url.query_pairs().into_owned().collect())
}

#[test]
fn separate_new_and_returning_clients() -> Result<()> {
    let initial = params(REDIRECT, None)?;
    assert_eq!(initial["client_id"], REGISTER);
    assert_eq!(initial["agent_name_hint"], "ForgeGlimpse");
    assert_eq!(initial["redirect_uri"], REDIRECT);
    assert_eq!(initial["code_challenge_method"], "S256");
    assert_eq!(initial["nonce"], "nonce");
    assert_eq!(initial["state"], "state");
    let previous = json!({"client_id":"saved","sub":"synthetic","access_token":"unused","refresh_token":"unused","id_token":"hint"});
    let returning = params(REDIRECT, Some(&previous))?;
    assert_eq!(returning["client_id"], "saved");
    assert_eq!(returning["id_token_hint"], "hint");
    assert!(!returning.contains_key("agent_name_hint"));
    let logout = signed_out(&previous);
    let again = params(REDIRECT, Some(&logout))?;
    assert_eq!(again["client_id"], "saved");
    assert!(!again.contains_key("id_token_hint"));
    assert!(!logout.to_string().contains("unused"));
    assert_eq!(logout["sub"], "synthetic");
    assert!(registration(Some("swapped"), Some(&previous)).is_err());
    assert!(registration(Some(REGISTER), None).is_err());
    assert!(registration(None, None).is_err());
    assert_eq!(registration(None, Some(&previous))?, "saved");
    Ok(())
}

#[test]
fn requires_loopback_redirect() {
    for url in [
        "http://localhost:8080/callback",
        "http://127.0.0.1:8888/cb?a=1",
        "https://example.org/callback",
        "http://127.0.0.1.example.org/",
    ] {
        assert!(params(url, None).is_err());
    }
}

// A synthetic subject signed by a throwaway RSA key. Only the public modulus and
// a signature over this fixed test data are kept here.
#[test]
fn signed_identity_binds_client_and_nonce() -> Result<()> {
    let keys: JwkSet = serde_json::from_value(
        json!({"keys":[{"kty":"RSA","kid":"fixture","alg":"RS256","e":"AQAB","n":"nBMDNSOAuFCpNi0hC2GpBBBGVFkNoWMkRCLrJInaGcX1ldToqDiw_gP6zwSy-sigchFJQfZ7iMxaK3_J3R-7VOewbJsJdfoiJcZxXgsp3X23sZYtZAt7jkAIUqWVAJnIY0pFx5bZo2vcisQWruhSrbN8nu7dMs8yDX3ounEd3L7adQD4ZQQ5dkkSLTmjAKHWYY2s6o-ZWoPWSlXC93zDMXAvm025wn4ailw180ZGa1op8MyJOg9RogbVPJSzmbvliOyX6JAauDzd1ozk-gDHLGaq3GBAmzyvnOicDQsJjdr0apDD7CHKxMOW1li1wtwI4TB4NVcTeL9_q5w6YtNRTQ"}]}),
    )?;
    let head = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"fixture"}"#);
    let body=URL_SAFE_NO_PAD.encode(r#"{"iss":"https://auth.openai.com","aud":"example","sub":"synthetic","nonce":"only-tests","exp":4102444800}"#);
    let sig = "kgf768zJjMIlB7xL9xvWQAdyyJ-_Gfa_IKn5Bw8EfQ3-dEeEW1nQHs7qyX7wWqgFgNGENr6rM531Dvm5ayIGdqc-mdBMjWnUY6NNFhricQZ3h6pEto650IUeGWYJMkqxmC4OdbmE0JRN8mA7uOE6GSyS3C0B9w1LyiV3RBb1nNAGKc_nWz9szF764vxUsmwpJjWO6ujj0OP_n8rsNfGndgnbOZFJWc9O_zGKOi3OiYL40IQ9rimp7B56-offFGV4R-CqeQ8gJh5123Zabyj2tvY5iyrTsAjCsWKYkXIBikinvYMIVMDQrhl5iEWbbeela5wVkh2ksl4C_ijH83FDtg";
    let jwt = format!("{head}.{body}.{sig}");
    assert_eq!(
        identity(&jwt, "example", "only-tests", &keys)?["sub"],
        "synthetic"
    );
    assert!(identity(&jwt, "other", "only-tests", &keys).is_err());
    assert!(identity(&jwt, "example", "wrong", &keys).is_err());
    assert!(identity(&format!("{jwt}A"), "example", "only-tests", &keys).is_err());
    Ok(())
}

#[tokio::test]
async fn rotating_permissions_and_credentials() -> Result<()> {
    let original = json!({"client_id":"test","sub":"subject","scope":SCOPE,"refresh_token":"first","id_token":"previous-id"});
    let mut tokens = json!({"access_token":"new","token_type":"bearer","expires_in":3600,"refresh_token":"second"});
    let replaced = replace_tokens(original.clone(), &tokens)?;
    assert_eq!(replaced["client_id"], "test");
    assert_eq!(replaced["scope"], SCOPE);
    assert_eq!(replaced["refresh_token"], "second");
    assert_eq!(replaced["id_token"], "previous-id");
    assert!(refresh(&replaced).await?.is_none());
    tokens["scope"] = json!("openid profile email");
    assert!(replace_tokens(original, &tokens).is_err());
    assert!(terminal_error(&json!({"error":"invalid_grant"})));
    assert!(terminal_error(
        &json!({"error":{"code":"refresh_token_reused"}})
    ));
    assert!(!terminal_error(&json!({"error":"service_unavailable"})));
    Ok(())
}

#[test]
fn errors_have_safe_status_classes() {
    for (code, expected) in [(429, "rate_limit"), (401, "unauthorized")] {
        assert_eq!(
            status_code(reqwest::StatusCode::from_u16(code).unwrap())
                .unwrap_err()
                .to_string(),
            expected
        )
    }
}
