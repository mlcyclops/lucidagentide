//! Characterization: a 1024-bit RSA signing key is refused (ring accepts 2048..=8192 bits only).
//!
//! TS behavior differs: `crypto.subtle.importKey` + `verify` in `desktop/collab/relay_auth.ts` accept a
//! 1024-bit key and return `true` for this exact token and JWKS (checked on Bun at authoring time). The token
//! is a valid RS256 JWT with admissible claims signed by a throwaway 1024-bit key (openssl); the refusal can
//! only come from the key size. Fail-closed, so the deviation is safe; see PORTING.md.
use lucid_relay_client::relay_auth::{AuthVerdict, FirebaseVerifier, FirebaseVerifierConfig};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};
use std::sync::Arc;

const TOKEN: &str = "eyJhbGciOiJSUzI1NiIsImtpZCI6ImsxMDI0IiwidHlwIjoiSldUIn0.eyJzdWIiOiJ1MSIsImVtYWlsIjoiYUBiLmNvbSIsImVtYWlsX3ZlcmlmaWVkIjp0cnVlLCJhdWQiOiJsdWNpZC1hZ2VudCIsImlzcyI6Imh0dHBzOi8vc2VjdXJldG9rZW4uZ29vZ2xlLmNvbS9sdWNpZC1hZ2VudCIsImlhdCI6MTc5OTk5OTAwMCwiZXhwIjoxODAwMDAzMDAwLCJwcmVtaXVtIjp0cnVlLCJmaXJlYmFzZSI6eyJzaWduX2luX3Byb3ZpZGVyIjoiZ29vZ2xlLmNvbSJ9fQ.YGYlEFU__ZGrZom1Yko_BejPYW7NIm-G6GfiWz2MhpIs50CFCDtLxFzUr_zz2GDKKwfbKp27rU4_5yWClL9tBRJMlJgtaWvy9lWwGspXmmRQnCj32xGF0iM2gAZOlQz4m_QNgDWt9uxZrcjXohKSdZdPkd3qMZ2xIRybYplLRoE";
const JWKS: &str = r#"{"keys":[{"kty":"RSA","n":"2lB2w18o8paY5zE3dHd4X3FX8udPzDeIIaTEkaYIa0k4DC4db9-yl6AHXQhVmaqAOuCI1e61jTIye-A_d_voS5H1HMQhVKK7j1qTSR95xOZnpLAwJooaqM-obH7njf3jHBtZb2N0ZaIfx1zEsVWRqAgoFUOO6vvRAWjg7IKRVSc","e":"AQAB","kid":"k1024","alg":"RS256","use":"sig"}]}"#;

struct Jwks;

impl Fetch for Jwks {
    fn fetch(&self, _req: &HttpRequest) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: JWKS.into(),
        })
    }
}

#[test]
fn rsa_1024_bit_key_is_refused_though_ts_webcrypto_accepts_it() {
    let mut v = FirebaseVerifier::new(
        FirebaseVerifierConfig {
            project_id: "lucid-agent".into(),
            allowed_emails: Vec::new(),
            jwks_url: Some("https://fake.jwks.local/keys".into()),
            now: Some(Arc::new(|| 1_800_000_000_000)),
            jwks_ttl_ms: None,
            clock_skew_sec: None,
        },
        Box::new(Jwks),
    );
    match v.verify(TOKEN) {
        AuthVerdict::Refused { reason, .. } => assert_eq!(reason, "bad signature"),
        other @ AuthVerdict::Ok { .. } => panic!("1024-bit key must be refused, got {other:?}"),
    }
}
