use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(FromRow, Serialize)]
pub struct JournalEntry {
    pub id: Uuid,
    pub company_id: Uuid,
    pub entry_no: String,
    pub entry_date: NaiveDate,
    pub memo: Option<String>,
    pub status: String,
    pub entry_type: String,
    pub reference: Option<String>,
    pub reversal_of_id: Option<Uuid>,
}

#[derive(FromRow, Serialize)]
pub struct JournalLine {
    pub id: Uuid,
    pub account_id: Uuid,
    pub account_code: String,
    pub account_name: String,
    pub description: Option<String>,
    pub debit: Decimal,
    pub credit: Decimal,
}

#[derive(Deserialize)]
pub struct CreateJournalReq {
    pub company_id: Uuid,
    pub entry_no: String,
    pub entry_date: NaiveDate,
    pub memo: Option<String>,
    pub reference: Option<String>,
    pub entry_type: Option<String>,
    pub lines: Vec<CreateJournalLineReq>,
}

#[derive(Deserialize)]
pub struct UpdateJournalReq {
    pub entry_no: String,
    pub entry_date: NaiveDate,
    pub memo: Option<String>,
    pub reference: Option<String>,
    pub lines: Vec<CreateJournalLineReq>,
}

#[derive(Deserialize)]
pub struct CreateJournalLineReq {
    pub account_id: Uuid,
    pub description: Option<String>,
    pub debit: Decimal,
    pub credit: Decimal,
}
