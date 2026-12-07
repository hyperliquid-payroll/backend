//! Maps a raw Soroban event's topics/value onto the specific events
//! payroll_vault emits (contracts/payroll_vault/src/events.rs), by
//! matching the first topic (always a Symbol naming the event).
use anyhow::{anyhow, Result};

use super::soroban_rpc::RawEvent;
use super::xdr_decode;

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    EmployerRegistered {
        employer: String,
    },
    Deposited {
        employer: String,
        amount: i128,
    },
    EmployeeRegistered {
        employer: String,
        employee: String,
        rate: i128,
    },
    EmployeeRateUpdated {
        employer: String,
        employee: String,
        new_rate: i128,
    },
    EmployeeRemoved {
        employee: String,
    },
    Claimed {
        employer: String,
        employee: String,
        payout: i128,
        fee: i128,
    },
    Paused {
        paused: bool,
    },
    AdminTransferred {
        old_admin: String,
        new_admin: String,
    },
    FeeBpsSet {
        bps: i128,
    },
    FeesWithdrawn {
        to: String,
        amount: i128,
    },
    AllocatedToYield {
        employer: String,
        amount: i128,
        shares_minted: i128,
    },
    DivestedFromYield {
        employer: String,
        shares: i128,
        amount: i128,
    },
}

impl DomainEvent {
    /// A stable, human-readable tag used for vault_events.event_type and
    /// for filtering/debugging; matches the symbol the contract publishes.
    pub fn type_tag(&self) -> &'static str {
        match self {
            DomainEvent::EmployerRegistered { .. } => "emp_reg",
            DomainEvent::Deposited { .. } => "deposit",
            DomainEvent::EmployeeRegistered { .. } => "emp_add",
            DomainEvent::EmployeeRateUpdated { .. } => "rate_set",
            DomainEvent::EmployeeRemoved { .. } => "emp_rm",
            DomainEvent::Claimed { .. } => "claim",
            DomainEvent::Paused { .. } => "paused",
            DomainEvent::AdminTransferred { .. } => "admin",
            DomainEvent::FeeBpsSet { .. } => "fee_set",
            DomainEvent::FeesWithdrawn { .. } => "fee_wd",
            DomainEvent::AllocatedToYield { .. } => "yld_in",
            DomainEvent::DivestedFromYield { .. } => "yld_out",
        }
    }
}

pub fn decode(raw: &RawEvent) -> Result<DomainEvent> {
    let topics: Vec<_> = raw
        .topic
        .iter()
        .map(|t| xdr_decode::decode(t))
        .collect::<Result<_>>()?;
    let value = xdr_decode::decode(&raw.value)?;

    let tag = topics
        .first()
        .and_then(xdr_decode::as_symbol)
        .ok_or_else(|| anyhow!("event has no leading symbol topic"))?;

    let addr = |i: usize| -> Result<String> {
        topics
            .get(i)
            .and_then(xdr_decode::as_address)
            .ok_or_else(|| anyhow!("expected an address at topic index {i}"))
    };
    let amount = || -> Result<i128> {
        xdr_decode::as_i128(&value).ok_or_else(|| anyhow!("expected an i128 event value"))
    };

    match tag.as_str() {
        "emp_reg" => Ok(DomainEvent::EmployerRegistered { employer: addr(1)? }),
        "deposit" => Ok(DomainEvent::Deposited {
            employer: addr(1)?,
            amount: amount()?,
        }),
        "emp_add" => Ok(DomainEvent::EmployeeRegistered {
            employer: addr(1)?,
            employee: addr(2)?,
            rate: amount()?,
        }),
        "rate_set" => Ok(DomainEvent::EmployeeRateUpdated {
            employer: addr(1)?,
            employee: addr(2)?,
            new_rate: amount()?,
        }),
        "emp_rm" => Ok(DomainEvent::EmployeeRemoved { employee: addr(1)? }),
        "claim" => {
            let (payout, fee) = xdr_decode::as_i128_pair(&value)?;
            Ok(DomainEvent::Claimed {
                employer: addr(1)?,
                employee: addr(2)?,
                payout,
                fee,
            })
        }
        "paused" => Ok(DomainEvent::Paused {
            paused: xdr_decode::as_bool(&value).ok_or_else(|| anyhow!("expected a bool value"))?,
        }),
        "admin" => {
            let vec = xdr_decode::as_vec(&value).ok_or_else(|| anyhow!("expected a 2-tuple"))?;
            let old_admin = vec.0.first().and_then(xdr_decode::as_address);
            let new_admin = vec.0.get(1).and_then(xdr_decode::as_address);
            match (old_admin, new_admin) {
                (Some(old_admin), Some(new_admin)) => Ok(DomainEvent::AdminTransferred {
                    old_admin,
                    new_admin,
                }),
                _ => Err(anyhow!("expected two addresses in admin event value")),
            }
        }
        "fee_set" => Ok(DomainEvent::FeeBpsSet { bps: amount()? }),
        "fee_wd" => Ok(DomainEvent::FeesWithdrawn {
            to: addr(1)?,
            amount: amount()?,
        }),
        "yld_in" => {
            let (amount, shares_minted) = xdr_decode::as_i128_pair(&value)?;
            Ok(DomainEvent::AllocatedToYield {
                employer: addr(1)?,
                amount,
                shares_minted,
            })
        }
        "yld_out" => {
            let (shares, amount) = xdr_decode::as_i128_pair(&value)?;
            Ok(DomainEvent::DivestedFromYield {
                employer: addr(1)?,
                shares,
                amount,
            })
        }
        other => Err(anyhow!("unrecognized event topic: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use stellar_xdr::curr::{
        AccountId, Int128Parts, PublicKey, ScAddress, ScSymbol, ScVal, ScVec, StringM, Uint256,
        WriteXdr,
    };

    fn b64(val: ScVal) -> String {
        val.to_xdr_base64(stellar_xdr::curr::Limits::none())
            .unwrap()
    }

    fn symbol(s: &str) -> String {
        b64(ScVal::Symbol(ScSymbol(StringM::from_str(s).unwrap())))
    }

    fn address(byte: u8) -> (String, [u8; 32]) {
        let bytes = [byte; 32];
        let val = ScVal::Address(ScAddress::Account(AccountId(
            PublicKey::PublicKeyTypeEd25519(Uint256(bytes)),
        )));
        (b64(val), bytes)
    }

    fn i128_val(v: i128) -> ScVal {
        ScVal::I128(Int128Parts {
            hi: (v >> 64) as i64,
            lo: (v as u128 & u64::MAX as u128) as u64,
        })
    }

    fn raw(topics: Vec<String>, value: ScVal) -> RawEvent {
        RawEvent {
            ledger: 100,
            ledger_closed_at: "2024-01-01T00:00:00Z".to_string(),
            tx_hash: "deadbeef".to_string(),
            topic: topics,
            value: b64(value),
        }
    }

    #[test]
    fn decodes_deposit() {
        let (employer_b64, employer_bytes) = address(1);
        let event = raw(vec![symbol("deposit"), employer_b64], i128_val(1_000));
        let decoded = decode(&event).unwrap();
        let expected_employer = stellar_strkey::ed25519::PublicKey(employer_bytes).to_string();
        assert_eq!(
            decoded,
            DomainEvent::Deposited {
                employer: expected_employer,
                amount: 1_000,
            }
        );
    }

    #[test]
    fn decodes_claim_tuple() {
        let (employer_b64, _) = address(1);
        let (employee_b64, _) = address(2);
        let value = ScVal::Vec(Some(ScVec(
            vec![i128_val(975), i128_val(25)].try_into().unwrap(),
        )));
        let event = raw(vec![symbol("claim"), employer_b64, employee_b64], value);
        let decoded = decode(&event).unwrap();
        match decoded {
            DomainEvent::Claimed { payout, fee, .. } => {
                assert_eq!(payout, 975);
                assert_eq!(fee, 25);
            }
            other => panic!("expected Claimed, got {other:?}"),
        }
    }

    #[test]
    fn decodes_employee_registered() {
        let (employer_b64, _) = address(1);
        let (employee_b64, _) = address(2);
        let event = raw(
            vec![symbol("emp_add"), employer_b64, employee_b64],
            i128_val(10),
        );
        let decoded = decode(&event).unwrap();
        match decoded {
            DomainEvent::EmployeeRegistered { rate, .. } => assert_eq!(rate, 10),
            other => panic!("expected EmployeeRegistered, got {other:?}"),
        }
    }

    #[test]
    fn decodes_paused() {
        let event = raw(vec![symbol("paused")], ScVal::Bool(true));
        assert_eq!(
            decode(&event).unwrap(),
            DomainEvent::Paused { paused: true }
        );
    }

    #[test]
    fn unrecognized_topic_is_an_error() {
        let event = raw(vec![symbol("made_up_event")], i128_val(1));
        assert!(decode(&event).is_err());
    }

    #[test]
    fn type_tag_matches_the_contracts_own_symbol() {
        assert_eq!(DomainEvent::Paused { paused: false }.type_tag(), "paused");
    }
}
