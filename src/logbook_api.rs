//! Phase C placeholder — implemented next, after clubs are tested.
use crate::auth::AuthState;
use axum::Router;

pub fn logbook_api_routes() -> Router<AuthState> {
    Router::new()
}
