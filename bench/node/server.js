// Fastify + pg, one process per core.
import cluster from 'node:cluster'
import Fastify from 'fastify'
import pg from 'pg'
const N = Number(process.env.WORKERS ?? 4)
if (cluster.isPrimary) for (let i = 0; i < N; i++) cluster.fork()
else {
  const db = new pg.Pool({ connectionString: process.env.DATABASE_URL, max: 4 })
  const map = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }
  const e = s => String(s).replace(/[&<>"']/g, c => map[c])
  const page = (t, b) => `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${e(t)}</title></head><body>${b}</body></html>`
  const app = Fastify()
  app.addHook('onRequest', async (_, r) => { r.type('text/html; charset=utf-8') })
  app.get('/hello/:n', async q => page('Hello', `<h1>Hello ${e(q.params.n)}</h1>`))
  app.get('/notes/:id', async (q, r) => {
    const { rows: [n] } = await db.query({ name: 'one', text: 'SELECT id, title, body FROM note WHERE id = $1', values: [q.params.id] })
    return n ? page(n.title, `<article><h1>${e(n.title)}</h1><p>${e(n.body)}</p></article>`) : r.code(404).send('')
  })
  app.get('/list', async () => {
    const { rows } = await db.query({ name: 'list', text: 'SELECT id, title, body FROM note ORDER BY id DESC LIMIT $1', values: [50] })
    return page('Notes', `<ul>${rows.map(n => `<li><a href="/notes/${n.id}">${e(n.title)}</a><p>${e(n.body)}</p></li>`).join('')}</ul>`)
  })
  await app.listen({ port: Number(process.env.PORT), host: '127.0.0.1' })
}
