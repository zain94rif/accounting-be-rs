use axum::{routing::get, Router};
use sqlx::PgPool;
use topcoat::router::tower::TowerService;

use crate::{auth, routes};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
}

pub fn build_app(db: PgPool, frontend: topcoat::router::Router) -> Router {
    let state = AppState { db: db.clone() };

    // Endpoint publik: health + login. Cookie manager dipasang lebih dulu agar
    // extractor `Cookies` tersedia di handler auth.
    let public = Router::new()
        .route("/health", get(|| async { "ok" }))
        .merge(auth::router())
        .layer(auth::cookie_layer());

    // Endpoint privat: semua butuh sesi aktif. company_id diambil dari
    // `AuthUser` (session), bukan dari body/query yang bisa dimanipulasi klien.
    let protected = Router::new()
        .merge(auth::me_router())
        .merge(routes::router())
        .layer(auth::RequireAuth)
        .layer(auth::AuthStateLayer::new(db))
        .layer(auth::cookie_layer());

    Router::new()
        .merge(public)
        .merge(protected)
        .fallback_service(TowerService::new(frontend))
        .with_state(state)
}
