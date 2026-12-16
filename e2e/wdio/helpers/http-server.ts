import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';

/** Fixed so the specs can name it in request URLs; `onPrepare` checks that it is free. */
export const HTTP_PORT = 39123;
export const HTTP_BASE = `http://127.0.0.1:${HTTP_PORT}`;
/** Nothing listens there: a send gets "connection refused". */
export const CLOSED_PORT = 1;

export interface LoggedRequest {
  method: string;
  path: string;
}

/** What a spec reads back through `GET /__log`; `/__*` calls are not logged themselves. */
const log: LoggedRequest[] = [];

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'content-type': 'application/json' });
  res.end(JSON.stringify(body));
}

function readBody(req: IncomingMessage): Promise<string> {
  return new Promise((done, fail) => {
    const chunks: Buffer[] = [];
    req.on('data', (chunk: Buffer) => chunks.push(chunk));
    req.on('end', () => done(Buffer.concat(chunks).toString('utf8')));
    req.on('error', fail);
  });
}

/** Deterministic bytes with NULs in them, so the app sees binary content. */
function bytes(n: number): Buffer {
  const out = Buffer.alloc(n);
  for (let i = 0; i < n; i++) out[i] = (i * 31 + 7) % 256;
  return out;
}

async function handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
  const url = new URL(req.url ?? '/', HTTP_BASE);
  const path = url.pathname;
  const method = req.method ?? 'GET';
  const body = await readBody(req);

  if (path === '/__log') {
    if (method === 'DELETE') log.length = 0;
    json(res, 200, log);
    return;
  }
  log.push({ method, path: `${path}${url.search}` });

  const [, route, arg] = path.split('/');
  const n = Number(arg);
  switch (route) {
    case 'echo':
      json(res, 200, {
        method,
        path,
        query: Object.fromEntries(url.searchParams),
        headers: req.headers,
        body,
      });
      return;
    case 'status':
      json(res, n, { status: n });
      return;
    case 'redirect':
      res.writeHead(302, { location: n > 1 ? `/redirect/${n - 1}` : '/echo' });
      res.end();
      return;
    case 'slow': {
      const timer = setTimeout(() => {
        res.writeHead(200, { 'content-type': 'text/plain' });
        res.end(`waited ${n} s`);
      }, n * 1000);
      // A cancelled send closes the socket: the timer must not write to it afterwards.
      res.on('close', () => clearTimeout(timer));
      return;
    }
    case 'bytes':
      res.writeHead(200, { 'content-type': 'application/octet-stream' });
      res.end(bytes(n));
      return;
    case 'large':
      res.writeHead(200, { 'content-type': 'text/plain' });
      res.end(Buffer.alloc(n * 1024 * 1024, 'carapace e2e large body line\n'));
      return;
    default:
      json(res, 404, { error: 'no such route' });
  }
}

/**
 * The HTTP server of the requests spec, on loopback only: `/echo` (method, path, query, headers
 * and body as JSON), `/status/{n}`, `/redirect/{n}` (n hops, then `/echo`), `/slow/{s}`,
 * `/bytes/{n}` (octet-stream), `/large/{MiB}` (text/plain, over the 5 MiB display cap), and
 * `/__log` (GET lists the calls since the last DELETE).
 */
export function startHttpServer(): Promise<Server> {
  const server = createServer((req, res) => {
    handle(req, res).catch(() => {
      if (!res.headersSent) res.writeHead(500);
      res.end();
    });
  });
  return new Promise((done, fail) => {
    server.once('error', fail);
    server.listen(HTTP_PORT, '127.0.0.1', () => done(server));
  });
}

/** The calls the server received since the last `clearHttpLog`, from a spec worker. */
export async function httpLog(): Promise<LoggedRequest[]> {
  const res = await fetch(`${HTTP_BASE}/__log`);
  return (await res.json()) as LoggedRequest[];
}

export async function clearHttpLog(): Promise<void> {
  await fetch(`${HTTP_BASE}/__log`, { method: 'DELETE' });
}
