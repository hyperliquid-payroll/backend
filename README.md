# Hyper-Liquid Payroll — backend

Indexes vault events, tracks yield-source allocations, and brokers SEP-24/31 anchor interactions for withdrawals.

## Overview

Employers deposit USDC into a Soroban vault that routes idle treasury capital into Stellar-native yield sources (Blend lending pools, tokenized T-bills). Employee balances accrue per ledger close (~5s). On withdrawal, SEP-24/SEP-31 anchors and Stellar's path-payment engine unwrap accrued yield-bearing shares and settle in the worker's local currency (NGNC, ARST, etc.) straight to mobile money or bank rails.

## Stack

- Rust, Tokio, Axum
- Talks to Soroban RPC and (where relevant) off-chain data sources

## Getting started

```bash
cp .env.example .env
cargo run
```

`GET /healthz` is wired up as a baseline liveness check.

## Status

Boilerplate scaffold — routes and the Soroban RPC client are stubs pending
the `payroll_vault` contract interface.
