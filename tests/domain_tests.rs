//! Test unit/domain untuk aturan akuntansi inti yang tidak butuh database.

use rust_decimal::Decimal;
use std::str::FromStr;

fn d(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

fn balanced(lines: &[(Decimal, Decimal)]) -> bool {
    if lines.len() < 2 {
        return false;
    }
    if lines.iter().any(|(debit, credit)| {
        *debit < Decimal::ZERO
            || *credit < Decimal::ZERO
            || (*debit > Decimal::ZERO && *credit > Decimal::ZERO)
            || (*debit == Decimal::ZERO && *credit == Decimal::ZERO)
    }) {
        return false;
    }
    let total_debit: Decimal = lines.iter().map(|l| l.0).sum();
    let total_credit: Decimal = lines.iter().map(|l| l.1).sum();
    total_debit == total_credit
}

#[test]
fn balanced_journal_passes() {
    assert!(balanced(&[(d("100.00"), d("0")), (d("0"), d("100.00"))]));
    assert!(balanced(&[
        (d("50.00"), d("0")),
        (d("25.00"), d("0")),
        (d("0"), d("75.00")),
    ]));
}

#[test]
fn unbalanced_journal_fails() {
    assert!(!balanced(&[(d("100.00"), d("0")), (d("0"), d("99.99"))]));
}

#[test]
fn journal_requires_at_least_two_lines() {
    assert!(!balanced(&[(d("100.00"), d("0"))]));
    assert!(!balanced(&[]));
}

#[test]
fn line_cannot_be_debit_and_credit_at_once() {
    assert!(!balanced(&[(d("10"), d("10")), (d("0"), d("0"))]));
}

#[test]
fn reversal_swaps_debit_and_credit() {
    let original = [(d("250"), d("0")), (d("0"), d("250"))];
    let reversed: Vec<(Decimal, Decimal)> = original
        .iter()
        .map(|(debit, credit)| (*credit, *debit))
        .collect();
    assert!(balanced(&reversed));
}
