import pg from "pg";

export const pool = new pg.Pool({
  connectionString: process.env.DATABASE_URL,
  max: 10,
  connectionTimeoutMillis: 10_000,
  statement_timeout: 15_000,
  idle_in_transaction_session_timeout: 30_000,
});
pool.on("error", (err) => console.error("database connection lost:", err.message));

export type Db = pg.Pool | pg.PoolClient;

export async function transaction<T>(work: (client: pg.PoolClient) => Promise<T>): Promise<T> {
  const client = await pool.connect();
  let broken = false;
  try {
    await client.query("BEGIN");
    const result = await work(client);
    await client.query("COMMIT");
    return result;
  } catch (err) {
    await client.query("ROLLBACK").catch(() => { broken = true; });
    throw err;
  } finally {
    client.release(broken);
  }
}

const schema = `
CREATE TABLE IF NOT EXISTS users (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  email text NOT NULL UNIQUE,
  password text NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  token_hash bytea PRIMARY KEY,
  user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
  expires timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_user ON sessions (user_id);
CREATE TABLE IF NOT EXISTS papers (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  owner_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
  title text NOT NULL,
  kind text NOT NULL CHECK (kind IN ('contract', 'receipt', 'guarantee', 'other')),
  amount numeric(9,2) CHECK (amount >= 0),
  ends date,
  notes text NOT NULL,
  version integer NOT NULL DEFAULT 1,
  link_token text UNIQUE
);
CREATE INDEX IF NOT EXISTS papers_owner ON papers (owner_id, id DESC);
CREATE TABLE IF NOT EXISTS shares (
  paper_id bigint NOT NULL REFERENCES papers ON DELETE CASCADE,
  user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
  can_edit boolean NOT NULL,
  PRIMARY KEY (paper_id, user_id)
);
CREATE INDEX IF NOT EXISTS shares_user ON shares (user_id, paper_id DESC);
CREATE TABLE IF NOT EXISTS files (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  paper_id bigint NOT NULL REFERENCES papers ON DELETE CASCADE,
  name text NOT NULL,
  data bytea NOT NULL CHECK (octet_length(data) <= 1000000)
);
CREATE INDEX IF NOT EXISTS files_paper ON files (paper_id, id);
`;

export async function migrate(): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    try {
      await transaction(async (client) => {
        await client.query("SELECT pg_advisory_xact_lock(727274)");
        await client.query(schema);
      });
      return;
    } catch (err) {
      if (attempt >= 30) throw err;
      await new Promise((resolve) => setTimeout(resolve, 1000));
    }
  }
}
