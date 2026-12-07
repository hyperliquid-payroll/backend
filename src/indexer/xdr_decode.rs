//! Decodes the base64 XDR `ScVal`s Soroban RPC returns for event
//! topics/data into the plain values payroll_vault actually emits:
//! symbols (event names), addresses, i128 amounts, and small tuples of
//! those.
use anyhow::{anyhow, Context, Result};
use stellar_xdr::curr::{Limits, ReadXdr, ScVal, ScVec};

pub fn decode(b64: &str) -> Result<ScVal> {
    ScVal::from_xdr_base64(b64, Limits::none())
        .with_context(|| format!("failed to decode ScVal from base64: {b64}"))
}

pub fn as_symbol(val: &ScVal) -> Option<String> {
    match val {
        ScVal::Symbol(s) => Some(String::from_utf8_lossy(&s.0).into_owned()),
        _ => None,
    }
}

pub fn as_address(val: &ScVal) -> Option<String> {
    match val {
        ScVal::Address(stellar_xdr::curr::ScAddress::Account(stellar_xdr::curr::AccountId(
            stellar_xdr::curr::PublicKey::PublicKeyTypeEd25519(stellar_xdr::curr::Uint256(bytes)),
        ))) => Some(stellar_strkey::ed25519::PublicKey(*bytes).to_string()),
        ScVal::Address(stellar_xdr::curr::ScAddress::Contract(stellar_xdr::curr::Hash(bytes))) => {
            Some(stellar_strkey::Contract(*bytes).to_string())
        }
        _ => None,
    }
}

pub fn as_i128(val: &ScVal) -> Option<i128> {
    match val {
        ScVal::I128(parts) => Some(((parts.hi as i128) << 64) | (parts.lo as i128)),
        _ => None,
    }
}

pub fn as_bool(val: &ScVal) -> Option<bool> {
    match val {
        ScVal::Bool(b) => Some(*b),
        _ => None,
    }
}

pub fn as_vec(val: &ScVal) -> Option<&ScVec> {
    match val {
        ScVal::Vec(Some(v)) => Some(v),
        _ => None,
    }
}

/// A tuple `(i128, i128)`, as emitted by e.g. the claim and yield events.
pub fn as_i128_pair(val: &ScVal) -> Result<(i128, i128)> {
    let vec = as_vec(val).ok_or_else(|| anyhow!("expected a 2-tuple, got {val:?}"))?;
    match (vec.0.first(), vec.0.get(1)) {
        (Some(a), Some(b)) => {
            let a = as_i128(a).ok_or_else(|| anyhow!("expected i128 in tuple position 0"))?;
            let b = as_i128(b).ok_or_else(|| anyhow!("expected i128 in tuple position 1"))?;
            Ok((a, b))
        }
        _ => Err(anyhow!("expected a 2-tuple, got {val:?}")),
    }
}

/// A human-readable rendering used only for the raw audit log
/// (vault_events.data_json / topics_json), not for driving index updates.
pub fn describe(val: &ScVal) -> serde_json::Value {
    if let Some(s) = as_symbol(val) {
        return serde_json::json!(s);
    }
    if let Some(a) = as_address(val) {
        return serde_json::json!(a);
    }
    if let Some(i) = as_i128(val) {
        return serde_json::json!(i.to_string());
    }
    if let Some(b) = as_bool(val) {
        return serde_json::json!(b);
    }
    if let Some(vec) = as_vec(val) {
        return serde_json::Value::Array(vec.0.iter().map(describe).collect());
    }
    serde_json::json!(format!("{val:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use stellar_xdr::curr::{
        AccountId, Hash, Int128Parts, PublicKey, ScAddress, ScSymbol, ScVec, StringM, Uint256,
        WriteXdr,
    };

    fn round_trip(val: ScVal) -> ScVal {
        let b64 = val.to_xdr_base64(Limits::none()).unwrap();
        decode(&b64).unwrap()
    }

    #[test]
    fn decodes_a_symbol() {
        let sym = ScVal::Symbol(ScSymbol(StringM::from_str("deposit").unwrap()));
        let decoded = round_trip(sym);
        assert_eq!(as_symbol(&decoded), Some("deposit".to_string()));
    }

    #[test]
    fn decodes_a_contract_address() {
        let bytes = [7u8; 32];
        let val = ScVal::Address(ScAddress::Contract(Hash(bytes)));
        let decoded = round_trip(val);
        let expected = stellar_strkey::Contract(bytes).to_string();
        assert_eq!(as_address(&decoded), Some(expected));
        assert!(as_address(&decoded).unwrap().starts_with('C'));
    }

    #[test]
    fn decodes_an_account_address() {
        let bytes = [9u8; 32];
        let val = ScVal::Address(ScAddress::Account(AccountId(
            PublicKey::PublicKeyTypeEd25519(Uint256(bytes)),
        )));
        let decoded = round_trip(val);
        assert!(as_address(&decoded).unwrap().starts_with('G'));
    }

    #[test]
    fn decodes_a_large_i128() {
        // 10_000_000_000_000 won't fit in i64, exercising the hi/lo split.
        let value: i128 = 10_000_000_000_000_000_000;
        let parts = Int128Parts {
            hi: (value >> 64) as i64,
            lo: (value & u64::MAX as i128) as u64,
        };
        let decoded = round_trip(ScVal::I128(parts));
        assert_eq!(as_i128(&decoded), Some(value));
    }

    #[test]
    fn decodes_a_negative_i128() {
        let value: i128 = -500;
        let parts = Int128Parts {
            hi: (value >> 64) as i64,
            lo: (value as u128 & u64::MAX as u128) as u64,
        };
        let decoded = round_trip(ScVal::I128(parts));
        assert_eq!(as_i128(&decoded), Some(value));
    }

    #[test]
    fn decodes_a_tuple_of_two_i128s() {
        let a = Int128Parts { hi: 0, lo: 100 };
        let b = Int128Parts { hi: 0, lo: 5 };
        let val = ScVal::Vec(Some(ScVec(
            vec![ScVal::I128(a), ScVal::I128(b)].try_into().unwrap(),
        )));
        let decoded = round_trip(val);
        assert_eq!(as_i128_pair(&decoded).unwrap(), (100, 5));
    }

    #[test]
    fn decodes_a_bool() {
        let decoded = round_trip(ScVal::Bool(true));
        assert_eq!(as_bool(&decoded), Some(true));
    }
}
