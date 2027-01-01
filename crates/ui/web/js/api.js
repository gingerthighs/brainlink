// Two ways to the same answers. In the app, requests go to the program, which
// passes them on to the background service. On the web page they go to the
// server over HTTP.

export const inApp = Boolean(window.ipc);

export class Problem extends Error {
  constructor(message, code) {
    super(SAY[message] ?? message);
    this.code = code;
  }
}

const SAY = {
  "wrong password": "Das Passwort stimmt nicht.",
  "too many attempts, please wait a minute": "Zu viele Versuche. Bitte eine Minute warten.",
  "message is empty": "Die Nachricht ist leer.",
  "this is not an invitation code": "Das ist kein gültiger Einladungscode.",
};

// --- app ---------------------------------------------------------------------

const open = new Map();
let count = 0, hear = () => {}, reframe = () => {};

/// Called by the program.
window.brainlink = {
  answer(id, res) {
    const done = open.get(id);
    open.delete(id);
    done?.(res);
  },
  event(res) {
    hear(res);
  },
  frame(now) {
    reframe(now);
  },
};

/// Calls `run` when the window around the page changed.
export const onFrame = (run) => { reframe = run; };

/// Something only the program can do, such as choosing a folder.
export function local(op, fields = {}) {
  return new Promise((ok, no) => {
    const id = ++count;
    open.set(id, (res) => (res.type === "error" ? no(new Problem(res.message, res.code)) : ok(res)));
    window.ipc.postMessage(JSON.stringify({ id, op, ...fields }));
  });
}

// --- web page ------------------------------------------------------------------

const KEY = "brainlink-token";
let token = localStorage.getItem(KEY);
let signedOut = () => {};

export const hasToken = () => Boolean(token);

export function forget() {
  token = null;
  localStorage.removeItem(KEY);
  signedOut();
}

const post = (path, body, signal) => fetch(path, {
  signal,
  method: "POST",
  headers: { "Content-Type": "application/json", ...(token && { Authorization: `Bearer ${token}` }) },
  body: JSON.stringify(body),
}).catch(() => { throw new Problem("Der Server ist gerade nicht erreichbar.", "offline"); });

async function web(op, fields) {
  const res = await post("/api", { op, ...fields });
  const data = await res.json();
  if (res.status === 401 && op !== "login") {
    forget();
    throw new Problem("Bitte neu anmelden.", "denied");
  }
  if (!res.ok) throw new Problem(data.message, data.code);
  return data;
}

export async function signIn(password) {
  token = (await web("login", { password })).token;
  localStorage.setItem(KEY, token);
}

// --- both ------------------------------------------------------------------------

/// A request to the server.
export const ask = (op, fields = {}) => (inApp ? local("remote", { req: { op, ...fields } }) : web(op, fields));

/// Calls `run` for every event, and with `link` when the connection changed.
export function live(run, onSignOut) {
  signedOut = onSignOut ?? signedOut;
  if (inApp) {
    hear = (res) => run(res.type === "event" ? res.event : { event: "link", connected: true });
    return;
  }
  // A page that was left stays in the memory of the browser, and with it the
  // connection. A handful of those, and the browser opens no further ones.
  let left = false, stop = new AbortController();
  addEventListener("pagehide", () => { left = true; stop.abort(); });
  addEventListener("pageshow", () => { left = false; });
  (async () => {
    for (let wait = 1000; ; wait = Math.min(wait * 2, 15000)) {
      while (!token || left) await new Promise((ok) => setTimeout(ok, 500));
      try {
        const res = await post("/live", {}, (stop = new AbortController()).signal);
        if (res.status === 401) {
          forget();
          continue;
        }
        const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
        run({ event: "link", connected: true });
        wait = 1000;
        for (let rest = ""; ;) {
          const { value, done } = await reader.read();
          if (done) break;
          const lines = (rest + value).split("\n");
          rest = lines.pop();
          for (const line of lines) if (line) run(JSON.parse(line));
        }
      } catch { /* try again below */ }
      run({ event: "link", connected: false });
      await new Promise((ok) => setTimeout(ok, wait));
    }
  })();
}
