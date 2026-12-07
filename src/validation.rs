//! Validates Stellar addresses at the API boundary, so a malformed
//! address fails fast with a clear 400 instead of silently missing in a
//! database lookup (a 404 that looks identical to "not indexed yet") or
//! blowing up a downstream RPC/anchor call with a confusing error.
use stellar_strkey::Strkey;

use crate::error::AppError;

pub fn validate_stellar_address(address: &str) -> Result<(), AppError> {
    Strkey::from_string(address)
        .map(|_| ())
        .map_err(|_| AppError::BadRequest(format!("not a valid Stellar address: {address}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_well_formed_account_address() {
        // A real testnet account address (no secret material - this is
        // the public form).
        assert!(validate_stellar_address(
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF"
        )
        .is_ok());
    }

    #[test]
    fn rejects_garbage() {
        assert!(validate_stellar_address("not-an-address").is_err());
    }

    #[test]
    fn rejects_an_empty_string() {
        assert!(validate_stellar_address("").is_err());
    }

    #[test]
    fn rejects_a_valid_looking_but_checksum_broken_address() {
        // Same length/prefix as a real address, last char flipped so
        // the checksum no longer matches.
        assert!(validate_stellar_address(
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHG"
        )
        .is_err());
    }
}
