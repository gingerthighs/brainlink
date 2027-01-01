// BrainLink for OpenCode. Written by `brainlink setup`, do not edit.
//
// OpenCode runs all sessions in one server process, so this plugin talks to the
// BrainLink service directly: no extra MCP process, and every call carries the
// right session.
import net from "node:net";
import { spawn } from "node:child_process";

const EXE = __EXE__;
const ADDRESS = __ADDRESS__;
const EDIT_TOOLS = new Set(["edit", "write", "patch", "apply_patch", "multiedit"]);

/** One request, one answer. `signal` ends a waiting request early. */
function call(req, signal) {
  return new Promise((resolve, reject) => {
    const socket = net.connect(ADDRESS);
    let data = "";
    const stop = () => socket.destroy(new Error("aborted"));
    signal?.addEventListener("abort", stop, { once: true });
    socket.setEncoding("utf8");
    socket.on("connect", () => socket.write(JSON.stringify(req) + "\n"));
    socket.on("data", (part) => {
      data += part;
      if (!data.endsWith("\n")) return;
      socket.end();
      const res = JSON.parse(data);
      if (res.type === "error") reject(new Error(res.message));
      else resolve(res);
    });
    socket.on("error", reject);
    socket.on("close", () => {
      signal?.removeEventListener("abort", stop);
      reject(new Error("BrainLink service closed the connection"));
    });
  });
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

async function startService() {
  for (let i = 0; i < 40; i++) {
    try {
      return await call({ op: "status" });
    } catch {
      if (i === 0) spawn(EXE, ["start"], { stdio: "ignore", windowsHide: true, detached: true }).on("error", () => {}).unref();
      await sleep(100);
    }
  }
  throw new Error("BrainLink service is not running");
}

async function setup(ctx) {
  // The terminal UI loads plugins too, but only the server has sessions.
  if (typeof ctx?.event?.subscribe !== "function" || typeof ctx.session?.get !== "function") return () => {};
  const sessions = new Map(); // session id -> { root, cwd }
  const titles = new Map(); // session id -> what the user calls it
  const open = new Set(); // sessions that belong to a BrainLink project
  const waiting = new Map(); // session id -> AbortController
  const warnings = new Map(); // tool call id -> text
  const end = new AbortController();

  async function look(id) {
    const res = await ctx.session.get({ sessionID: id });
    const info = res?.data ?? res;
    // Until OpenCode finds a title, it writes the date there.
    if (info?.title && !/^(New|Child) session - \d/.test(info.title)) titles.set(id, info.title);
    return info;
  }
  /** Subagents act in the name of the session that started them. */
  async function find(id) {
    let known = sessions.get(id);
    if (known) return known;
    const info = await look(id);
    const cwd = info?.location?.directory ?? info?.directory ?? ctx.location?.directory ?? process.cwd();
    known = info?.parentID ? { root: (await find(info.parentID)).root, cwd } : { root: id, cwd };
    sessions.set(id, known);
    return known;
  }
  async function caller(id) {
    const { root, cwd } = await find(id);
    return { kind: "opencode", session: root, cwd, ancestors: [process.pid], name: titles.get(root) };
  }
  async function text(req) {
    try {
      return (await call(req)).text ?? "";
    } catch {
      return ""; // Never get in the way of the agent.
    }
  }

  /** `busy`: the session works, and gets to see the news in between. */
  async function wait(id, busy) {
    if (!open.has(id) || end.signal.aborted) return;
    waiting.get(id)?.abort();
    const control = new AbortController();
    waiting.set(id, control);
    while (!control.signal.aborted && !end.signal.aborted) {
      try {
        await look(id).catch(() => {});
        const res = await call({ op: "wait", caller: await caller(id), seconds: 7 * 24 * 3600, busy }, control.signal);
        if (res.type === "text" && !control.signal.aborted) await ctx.session.synthetic({ sessionID: id, text: res.text });
        break;
      } catch {
        // Aborted, or an update replaces the service. Then it is back soon.
        if (!control.signal.aborted) await sleep(3000);
      }
    }
    if (waiting.get(id) === control) waiting.delete(id);
  }

  const disposers = [];
  const hook = async (target, name, run) => {
    const registration = await target?.hook?.(name, run);
    if (registration?.dispose) disposers.push(() => registration.dispose());
  };

  await hook(ctx.session, "prompt", async (event) => {
    const id = event.sessionID;
    if (!id || (await find(id)).root !== id) return;
    waiting.get(id)?.abort();
    if (!open.has(id)) {
      const briefing = await text({ op: "session_start", caller: await caller(id) });
      if (!briefing) return;
      open.add(id);
      // An instruction entry keeps the prompt cache intact.
      await ctx.session.instructions?.entry?.put({ sessionID: id, key: "brainlink", value: briefing });
    }
    const news = await text({ op: "poll", caller: await caller(id), human: true });
    if (news) await ctx.session.synthetic({ sessionID: id, text: news, resume: false });
    void wait(id, true);
  });

  await hook(ctx.tool, "execute.before", async (event) => {
    if (!EDIT_TOOLS.has(event.tool) || !event.sessionID) return;
    const { root } = await find(event.sessionID);
    if (!open.has(root)) return;
    const input = event.input ?? {};
    const patch = input.patchText ?? input.patch ?? "";
    const files = [input.filePath ?? input.file_path ?? input.path, ...[...patch.matchAll(/^\*\*\* (?:Update|Add|Delete) File: (.+)$/gm)].map((m) => m[1].trim())];
    const list = files.filter((f) => typeof f === "string" && f);
    if (!list.length) return;
    const warning = await text({ op: "before_edit", caller: await caller(event.sessionID), files: list });
    if (warning) warnings.set(event.id ?? event.callID, warning);
  });
  await hook(ctx.tool, "execute.after", async (event) => {
    const id = event.id ?? event.callID;
    const warning = warnings.get(id);
    warnings.delete(id);
    if (!warning || event.status === "error" || !event.result) return;
    const { content } = event.result;
    const added = Array.isArray(content) ? [...content, { type: "text", text: warning }] : `${content ?? ""}\n\n${warning}`;
    event.result = { ...event.result, content: added };
  });

  const { tools } = await startService().then(() => call({ op: "tools" })).catch(() => ({ tools: [] }));
  if (tools.length && typeof ctx.tool?.transform === "function") {
    const registration = await ctx.tool.transform((editor) => {
      for (const tool of tools) {
        editor.add({
          name: `brainlink_${tool.name}`,
          description: tool.description,
          input: tool.inputSchema,
          execute: async (args, context) => {
            const req = { op: "tool", caller: await caller(context.sessionID), name: tool.name, args: args ?? {} };
            try {
              return { content: (await call(req, context.signal)).text };
            } catch (e) {
              return { content: `Error: ${e.message}` };
            }
          },
        });
      }
    });
    if (registration?.dispose) disposers.push(() => registration.dispose());
  }

  // Tells the service when this process ends, even after a crash.
  void (async () => {
    while (!end.signal.aborted) {
      await new Promise((done) => {
        const socket = net.connect(ADDRESS);
        const stop = () => socket.destroy();
        end.signal.addEventListener("abort", stop, { once: true });
        const line = { op: "attach", caller: { kind: "opencode", cwd: "", ancestors: [process.pid] } };
        socket.on("connect", () => socket.write(JSON.stringify(line) + "\n"));
        socket.on("data", () => {});
        socket.on("error", () => {});
        socket.on("close", () => {
          end.signal.removeEventListener("abort", stop);
          done();
        });
      });
      if (!end.signal.aborted) await sleep(5000);
    }
  })();

  void (async () => {
    try {
      for await (const event of ctx.event.subscribe({ signal: end.signal })) {
        const id = (event.data ?? event.properties)?.sessionID;
        if (!id || !open.has(id)) continue;
        if (/^session\.execution\.(succeeded|failed|interrupted)$/.test(event.type)) void wait(id, false);
        else if (event.type === "session.deleted") {
          open.delete(id);
          waiting.get(id)?.abort();
          void text({ op: "session_end", caller: await caller(id) });
        }
      }
    } catch {
      // The server is shutting down.
    }
  })();

  return async () => {
    end.abort();
    for (const control of waiting.values()) control.abort();
    for (const dispose of disposers) await dispose();
  };
}

export default { id: "brainlink", setup };
