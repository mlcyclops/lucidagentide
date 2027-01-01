// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the engine proves itself: it answers a new random question with a secret from its start line
//! (`docs/parity/engine-start-line.md`). TypeScript: `engineProof` in `desktop/engine_handoff.ts`.

use std::fmt;
use std::io;

use hmac::{Hmac, Mac as _};
use sha2::Sha256;

/// The header with the question, beside a health question.
pub const CHALLENGE_HEADER: &str = "x-lucid-challenge";

/// The secret of one start of the engine.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    /// A new one.
    ///
    /// # Errors
    /// The system gives no random bytes.
    pub fn new() -> io::Result<Self> {
        random_hex::<32>().map(Self)
    }

    #[cfg(test)]
    pub(crate) fn given(secret: &str) -> Self {
        Self(secret.to_owned())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    fn mac(&self, challenge: &str) -> Hmac<Sha256> {
        let mac = Hmac::new_from_slice(self.0.as_bytes()).expect("HMAC takes a key of any length");
        mac.chain_update(challenge)
    }

    /// What the engine answers to `challenge`.
    pub fn answer(&self, challenge: &str) -> String {
        hex(&self.mac(challenge).finalize().into_bytes())
    }

    /// Whether `answer` is the engine's to `challenge`.
    pub(crate) fn proves(&self, challenge: &str, answer: &str) -> bool {
        // Without stopping at the first difference.
        let own = self.answer(challenge);
        own.len() == answer.len()
            && own
                .bytes()
                .zip(answer.bytes())
                .fold(0, |d, (a, b)| d | (a ^ b))
                == 0
    }
}

/// It is never printed.
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// `N` random bytes as text.
///
/// # Errors
/// The system gives none.
pub fn random_hex<const N: usize>() -> io::Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)?;
    Ok(hex(&bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value that `desktop/engine_handoff_line.test.ts` expects of the engine as well.
    #[test]
    fn both_languages_give_the_same_answer() {
        let secret = Secret("d4".repeat(32));
        let answer = "436d48635d21de2f74ddf8a697c677f52fa77b569204c19774085c56b4ea9963";
        assert_eq!(secret.answer(&"0f".repeat(32)), answer);
        assert!(secret.proves(&"0f".repeat(32), answer));
        assert!(!secret.proves(&"1f".repeat(32), answer), "another question");
        assert!(
            !Secret("d5".repeat(32)).proves(&"0f".repeat(32), answer),
            "another secret"
        );
        assert!(!secret.proves(&"0f".repeat(32), ""), "no answer");
        assert_eq!(format!("{secret:?}"), "Secret(..)");
    }
}
