# OPlang

A programming language and web framework, built as one thing, for AI to write.

**Status:** idea stage. There is a draft design, and nothing runs yet.

## The idea

If AI writes the code, a language doesn't need to be designed around human typing. It should be designed so that mistakes don't compile.

- **Fast:** compiles through Rust to a single native program, with no garbage collector.
- **Secure by default:** SQL injection, cross-site scripting, missing permission checks and leaked secrets are meant to be compile errors.
- **Made for AI:** one way to do each thing, and compiler errors that come with a suggested fix.
- **Framework included:** routes, HTML, access rules and Postgres are part of the language.

These are design goals, not results. The first step is a benchmark to find out whether the speed goal holds up.
