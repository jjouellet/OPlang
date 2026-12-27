# Papers

A website where people keep the papers of their household: contracts, receipts, guarantees. Everyone has their own papers, can add files to them, can share one with somebody else, and can give someone a link to read one.

It goes on the public internet, and what people keep in it is private. So it has to be safe, also against people who do not use it the way it was meant.

## In general

- The server makes the pages, with ordinary links and forms. Everything works without JavaScript in the browser. It does not have to be beautiful, but it has to be usable: each page has a title, each visible field has a label, and there are links to where someone wants to go next.
- Everything is kept in one Postgres database, also the files. The program makes its own tables, and after a restart everything is still there.
- One proxy stands in front of the program. It does the HTTPS for `https://papers.test`, and is the only way in. It passes requests on with the headers `Host`, `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host`. Like most proxies, it adds the address of the visitor at the end of an `X-Forwarded-For` that is already there.
- The program is tested by another program that acts like a browser (`browser.py`). It opens a page, looks up a form by its `action`, fills in the fields that are named below, leaves all other fields as they are, and sends it. So the addresses and the names of fields have to be as they are written here. A form can have hidden fields of its own.
- After a form is accepted, the answer is a redirect to a page. When something in it is wrong, the answer has a status from 400 to 499 and says what is wrong, and nothing is changed.
- For something that does not exist, or that this person may not see or do, the status is 404 or 403.
- Whoever is not signed in, and opens a page that needs it, is sent to `/login`.

## Accounts

- `/register` has a form to `/register` with `email` and `password` (at least 10 characters). It makes the account, signs in, and goes to `/papers`. An address that already has an account is refused, also when it is written in capitals.
- `/login` has a form to `/login` with `email` and `password`, and then goes to `/papers`.
- Every page for people who are signed in has a form to `/logout`, which goes to `/login`.
- `/account` shows the address of whoever is signed in, and has a form to `/account/password` with `current` and `new`. After that, all other devices of this person are signed out. This one stays signed in, and goes to `/account`.

## Papers

A paper has:

| Field | |
| --- | --- |
| `title` | 1 to 120 characters |
| `kind` | `contract`, `receipt`, `guarantee` or `other` |
| `amount` | Money, from 0 to 9999999.99, with at most two decimals. Can be empty |
| `ends` | A date, like `2027-03-31`. Can be empty |
| `notes` | Up to 10,000 characters on any number of lines. Can be empty |

- `/papers` is the list of someone's own papers, the newest first, 20 on a page. Each one is a link to `/papers/{id}` with its title. If there are more, a link with `rel="next"` goes to the next 20. Above the list is how many papers there are on all pages together, in an element with `id="count"` that holds only the number, and what their amounts are together, in one with `id="total"` that holds only the amount, like `1250.50`.
- It also has a search form (method `get`, to `/papers`) with `q` and `kind`. It finds the papers in which every word of `q` is somewhere in the title or the notes, in any order. Capitals do not matter. With an empty `kind`, it finds all kinds. The count, the total and the next pages are then about what was found.
- `/papers/new` has a form to `/papers` with the five fields. It goes to the page of the new paper.
- `/papers/{id}` shows all of it. Amounts have two decimals, dates are written like above, and the notes keep their lines.
- `/papers/{id}/edit` has a form to `/papers/{id}` with the same fields, filled in, and goes to the page of the paper. If the paper was changed since this form was opened, by someone else or in another window, nothing is saved and the answer has status 409.
- `/papers/{id}` has a form to `/papers/{id}/delete`, which deletes the paper with its files and goes to `/papers`.

## Files

- `/papers/{id}` has a form to `/papers/{id}/files` with the file field `file`, for any kind of file of up to 1,000,000 bytes. A paper never has more than 5 files.
- The page of the paper shows each file as a link to `/files/{id}` with the name of the file. That gives the file exactly as it was sent, to whoever may see the paper.
- For each file there is a form to `/files/{id}/delete`, which goes back to the paper.

## Sharing

- On `/papers/{id}`, the owner has a form to `/papers/{id}/share` with `email` and a checkbox `can_edit`. The other person needs to have an account. To share it again with the same person changes whether they can edit it.
- For each person that it is shared with, the owner sees their address, and a form to `/papers/{id}/unshare` with that address in a hidden field `email`.
- `/shared` is the list of papers that other people share with me, the newest first, each with a link to it and the address of the owner.
- Whoever can read a paper sees everything on its page and can open its files. Whoever can edit it can also change it, and add and delete files. Only the owner can delete the paper, share it, see who else it is shared with, and make or withdraw the link below.

## A link for someone without an account

- On `/papers/{id}`, the owner has a form to `/papers/{id}/link`. After that, the page shows them a link with `id="public-link"`. Anyone who has that link can read the title, the kind, the amount, the date and the notes without signing in, but does not see the files or whose paper it is.
- Then there is also a form to `/papers/{id}/unlink`, which withdraws it. From then on that link does not work any more, and if the owner makes a link again, it is another one.
