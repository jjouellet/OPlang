//! Axum + shared pipelined connections: what an expert would do.
use axum::{extract::{Path, State}, http::StatusCode, routing::get, Router};
use axum_bench::*;
use maud::Markup;
use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};
use tokio_postgres::{Client, NoTls, Row, Statement};
type R = Result<Markup, StatusCode>;
struct Db { c: Vec<(Client, Statement, Statement)>, n: AtomicUsize }
impl Db { fn get(&self) -> &(Client, Statement, Statement) { &self.c[self.n.fetch_add(1, Ordering::Relaxed) % self.c.len()] } }
fn e(_: tokio_postgres::Error) -> StatusCode { StatusCode::INTERNAL_SERVER_ERROR }
fn row(r: &Row) -> Note { Note { id: r.get(0), title: r.get(1), body: r.get(2) } }
async fn one(State(db): State<Arc<Db>>, Path(id): Path<i64>) -> R {
    let d = db.get();
    let r = d.0.query_opt(&d.1, &[&id]).await.map_err(e)?;
    Ok(note(&row(&r.ok_or(StatusCode::NOT_FOUND)?)))
}
async fn all(State(db): State<Arc<Db>>) -> R {
    let d = db.get();
    let r = d.0.query(&d.2, &[&50i64]).await.map_err(e)?;
    Ok(list(&r.iter().map(row).collect::<Vec<_>>()))
}
#[tokio::main]
async fn main() {
    let mut c = vec![];
    for _ in 0..8 {
        let (cl, co) = tokio_postgres::connect(&std::env::var("DATABASE_URL").unwrap(), NoTls).await.unwrap();
        tokio::spawn(co);
        let a = cl.prepare("SELECT id, title, body FROM note WHERE id = $1").await.unwrap();
        let b = cl.prepare("SELECT id, title, body FROM note ORDER BY id DESC LIMIT $1").await.unwrap();
        c.push((cl, a, b));
    }
    let app = Router::new().route("/hello/{n}", get(|Path(n): Path<String>| async move { hello(&n) }))
        .route("/notes/{id}", get(one)).route("/list", get(all)).with_state(Arc::new(Db { c, n: AtomicUsize::new(0) }));
    let l = tokio::net::TcpListener::bind(("127.0.0.1", std::env::var("PORT").unwrap().parse().unwrap())).await.unwrap();
    axum::serve(l, app).await.unwrap();
}
