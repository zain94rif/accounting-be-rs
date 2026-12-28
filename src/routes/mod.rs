pub mod accounts;
pub mod company;
pub mod journals;
pub mod periods;
pub mod reports;
pub mod users;

use axum::Router;

pub fn router() -> Router<crate::app::AppState> {
    Router::new()
        .nest("/v1/accounts", accounts::router())
        .nest("/v1/company", company::router())
        .nest("/v1/journals", journals::router())
        .nest("/v1/periods", periods::router())
        .nest("/v1/reports", reports::router())
        .nest("/v1/users", users::router())
}
