use maud::{html, Markup, DOCTYPE};
pub struct Note {
    pub id: i64,
    pub title: String,
    pub body: String,
}
pub fn page(title: &str, body: Markup) -> Markup {
    html! { (DOCTYPE) html lang="en" { head { meta charset="utf-8"; meta name="viewport" content="width=device-width, initial-scale=1"; title { (title) } } body { (body) } } }
}
pub fn hello(name: &str) -> Markup {
    page("Hello", html! { h1 { "Hello " (name) } })
}
pub fn note(n: &Note) -> Markup {
    page(&n.title, html! { article { h1 { (n.title) } p { (n.body) } } })
}
pub fn list(l: &[Note]) -> Markup {
    page("Notes", html! { ul { @for n in l { li { a href={ "/notes/" (n.id) } { (n.title) } p { (n.body) } } } } })
}
