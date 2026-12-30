macro_rules! bail {
    ($message:expr) => {
        return Err(topcoat::Error::msg($message))
    };
}
mod accounts;
mod admin;
mod auth;
mod cash_flows;
mod components;
mod dashboard;
mod journals;
mod layout;
mod periods;
mod reports;
mod shared;

use sqlx::PgPool;
use topcoat::{cookie::CookieLayer, router::Router};

pub fn router(pool: PgPool) -> Router {
    Router::builder()
        .with(pool)
        .layer(CookieLayer::new())
        .layout(layout::root_layout)
        .page(dashboard::dashboard)
        .page(accounts::accounts)
        .page(journals::journals)
        .page(cash_flows::cash_flows)
        .page(reports::reports_page)
        .page(periods::periods_page)
        .page(admin::users_page)
        .page(admin::company_page)
        .page(admin::audit_logs_page)
        .page(auth::login)
        .route(accounts::account_create)
        .route(accounts::account_update)
        .route(accounts::account_delete)
        .route(journals::journal_post)
        .route(journals::journal_delete)
        .route(journals::journal_reverse)
        .route(cash_flows::cash_flow_create)
        .route(cash_flows::cash_flow_update)
        .route(cash_flows::cash_flow_delete)
        .route(cash_flows::cash_flow_post)
        .route(periods::period_create)
        .route(periods::period_close)
        .route(admin::user_invite)
        .route(admin::user_change_role)
        .route(admin::user_reset_password)
        .route(admin::company_update)
        .route(auth::login_submit)
        .route(auth::logout)
        .route(auth::health)
        .build()
}
