use axum::Router;
use sqlx::PgPool;
use topcoat::router::tower::TowerService;

use crate::routes;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
}

pub fn build_app(db: PgPool, frontend: topcoat::router::Router) -> Router {
    let state = AppState { db };

    Router::new()
        .merge(routes::router())
        .fallback_service(TowerService::new(frontend))
        .with_state(state)
}
