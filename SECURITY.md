# Security holes

If you have found one, please do not write about it in an issue, a pull request or anywhere else that everyone can read, until it is fixed. Report it here instead, where only the maintainers see it:

**[Report a vulnerability](https://github.com/labboy0276/OPlang/security/advisories/new)**

## What counts

- A program that the compiler accepts, and that lets someone see or change what its tables do not let them, without the word that says so, like `any_owner`.
- A way for a visitor to get into an account, to run code on the server, or to stop a program that has the normal limits.
- A way for a site on a server to get at another one, or at the server itself, after `oplang deploy`.
- A way for a server that someone broke into, or for a folder with a program from someone else, to do something on the computer where `oplang` runs.
- A way to get someone another `oplang` or another Docker image than the one that we put out, when they install or update it.
- A secret that ends up in a log, an error or a page.

Not everything is covered, and we know that. [THREAT_MODEL.md](THREAT_MODEL.md) says what is and what is not, and [SPEC.md](SPEC.md#known-gaps) lists the known gaps. A way to make one of those worse than it says there is worth a report too.

## What helps

The smallest program that shows it, what you did, what happened, and what should have happened. Only try it on a computer of your own, and never on the site of someone else.

## What happens then

There is no company behind OPlang, so an answer can take some days, and there is no reward. When it is fixed, there will be an advisory here that says what was wrong and since when, with your name if you like.

Only the newest version gets fixes. The web server of OPlang is a part of every program, so a site only has the fix after OPlang was updated and the site was put online again: `oplang update`, and then `oplang deploy`.

A hole in one site that was made with OPlang, but not in OPlang itself, is for whoever runs that site.
