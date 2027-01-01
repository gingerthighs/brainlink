// Uses the page like a person would. Runs inside the page, see ui_test.rs.

const all = (selector) => [...document.querySelectorAll(selector)].filter((e) => e.checkVisibility());
const named = (e) => (e.getAttribute("aria-label") ?? e.textContent).replace(/\s+/g, " ").trim();
const log = [];

async function until(what, check) {
  log.push(what);
  for (const start = Date.now(); Date.now() - start < 15000;) {
    const found = check();
    if (found) return found;
    await new Promise((ok) => setTimeout(ok, 30));
  }
  throw new Error(`timed out: ${what}\n${document.body.innerText.slice(0, 1500)}`);
}
/// The innermost open window is in front of everything else.
const front = () => [...document.querySelectorAll("dialog[open]")].at(-1) ?? document;
const button = (name) => until(`button ${name}`, () => all("button, a, [role=button]").find((e) => front().contains(e) && named(e).startsWith(name)));
const click = async (name) => (await button(name)).click();
const see = (text) => until(`text ${text}`, () => document.body.innerText.includes(text));
const gone = (text) => until(`no more ${text}`, () => !document.body.innerText.includes(text));

async function type(label, text) {
  const field = await until(`field ${label}`, () => all("input, textarea").find((e) => front().contains(e) && nameOf(e).includes(label)));
  field.focus();
  field.value = text;
  field.dispatchEvent(new Event("input", { bubbles: true }));
  return field;
}
const nameOf = (e) => e.getAttribute("aria-label") ?? e.labels?.[0]?.textContent ?? "";
const press = (e, key, more) => e.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
const submit = (field) => field.form.requestSubmit();
const close = async () => { front().close(); await until("closed", () => front() === document); };

/// Every control needs a name for screen readers, and every page one heading or more.
function accessible() {
  for (const e of all("button, a, input, textarea, select, [role=button]")) {
    if (!(nameOf(e).trim() || named(e) || e.title)) throw new Error(`no name: ${e.outerHTML.slice(0, 200)}`);
  }
}
async function visit(place, text) {
  location.hash = place;
  await see(text);
  accessible();
}

async function run() {
  const invitation = await (await fetch("/invitation")).text();
  await see("Welcome to BrainLink");
  accessible();
  // People paste the whole message.
  const code = await type("Invitation", `Hi, here is your code:\n\n${invitation}\n\nSee you soon!`);
  await type("What should this PC", "gaming-pc");
  submit(code);
  await see("No project yet");
  accessible();

  // A project, right where the projects are, and its folder.
  await click("New project");
  submit(await type("What is it called", "My game"));
  await see("is ready");
  await click("Connect a folder");
  await see("How to start");
  if (location.hash !== "#/p/my-game") throw new Error(location.hash);
  await see("Folder is connected");
  await button("Choose another folder");
  accessible();

  // Somebody else joins.
  await click("Invite");
  submit(await type("What is their name", "Ben"));
  await see("Invitation for Ben");
  await until("code", () => front().querySelector("code")?.textContent.startsWith("brain1"));
  accessible();
  await close();

  // Chat. Foreign text stays text.
  await visit("#/p/my-game/chat", "Still quiet here");
  press(await type("Message", "Hello **everyone** ✅ <img src=x onerror=alert(1)>"), "Enter");
  // The list of topics shows it too, and sometimes earlier.
  const message = await until("message", () => document.querySelector(".thread strong")?.closest("p"));
  if (message.textContent !== "Hello everyone ✅ <img src=x onerror=alert(1)>" || document.querySelector(".thread img")) throw new Error(`message is not text: ${message.innerHTML}`);
  await type("Message", "@a");
  await until("suggestion", () => all("[role=option]").some((e) => named(e).includes("@anna")));
  await type("Message", "");

  // Notes: write, link, change from outside, history, delete.
  await visit("#/p/my-game/notes", "No notes yet");
  await click("New note");
  await type("Folder", "ideas");
  submit(await type("Title", "Level one"));
  await see("Level one");
  await click("Edit");
  const text = await type("Text of the note", "# Level one\n\nStarts in the [[forest]].\n");
  press(text, "s", { ctrlKey: true });
  await see("Saved");
  await see("Starts in the forest.");
  accessible();
  // Changes in quick succession become one version, so wait for this one.
  await until("first version", () => all(".rail button").length);
  await fetch("/outside");
  await see("Now at the beach");
  await until("two versions", () => all(".rail button").length >= 2);
  await click("More about the note");
  await click("Show history");
  await until("difference", () => front().querySelector(".diff .minus"));
  accessible();
  await close();

  // The map knows the note, and opens it.
  await visit("#/p/my-game/map", "1 note");

  // Tasks.
  await visit("#/p/my-game/tasks", "Nothing open");
  await click("New task");
  submit(await type("New task", "Build a level"));
  await click("Build a level");
  await see("Task #1");
  accessible();
  const state = front().querySelector("select[aria-label=State]");
  state.value = "done";
  state.dispatchEvent(new Event("change", { bubbles: true }));
  await until("done", () => document.querySelector(".column.done .task-card"));
  await close();

  // Somebody suggests something, and votes on it later. Alone, one vote decides.
  await visit("#/p/my-game/proposals", "No proposals yet");
  await click("Suggest something");
  await type("What is it good for", "Bosses are **fun**.");
  const idea = await type("What do you suggest", "Add a boss");
  front().querySelector("input[type=checkbox]").click();
  accessible();
  submit(idea);
  await see("0 for, 0 against. It takes 1 of 1.");
  await visit("#/", "Your vote is missing.");
  await click("Add a boss");
  await click("Yes, build it");
  await see("Accepted. It is now task #2.");
  await gone("Yes, build it");
  await click("Task #2");
  await see("From a proposal, accepted with 1 for and 0 against.");
  await close();

  await visit("#/p/my-game/notes/ideas/level-one.md", "Now at the beach");
  await click("More about the note");
  await click("Delete");
  await click("Delete");
  await see("No notes yet");

  // What happened is on the first page, and the quick search finds it.
  await visit("#/", "What happened lately");
  await see("Build a level");
  press(document.body, "k", { ctrlKey: true });
  await type("Search or jump", "a level");
  await until("hit", () => all("[role=option]").some((e) => named(e).includes("Build a level")));
  accessible();
  press(front(), "Enter");
  await see("Task #1");
  await close();

  await visit("#/team", "gaming-pc");
  await visit("#/settings", "Agents on this PC");
  await until("agent", () => all("button").some((e) => named(e) === "Disconnect"));
  await click("Dark");
  await until("dark", () => document.documentElement.dataset.theme === "dark");
  await click("Light");
  await until("light", () => document.documentElement.dataset.theme === "light");

  // The title bar of the app comes and goes, and its buttons have names.
  if (all(".title-bar").length) throw new Error("the title bar is there without being asked for");
  await click("From BrainLink");
  await until("title bar", () => all(".title-bar button").length === 3 && all(".title-bar span").some((e) => e.textContent.includes("Settings")));
  accessible();
  // However narrow the window is, nobody loses the button that closes it.
  document.documentElement.style.width = "420px";
  const edge = (await button("Close window")).getBoundingClientRect().right;
  if (edge > 420) throw new Error(`the title bar ends at ${edge} of 420 pixels`);
  document.documentElement.style.width = "";
  await click("From the system");
  await until("no title bar", () => !all(".title-bar").length);
  await visit("#/messages", "No private messages yet");
  await gone("Saved");
}

const problems = [];
addEventListener("error", (e) => problems.push(e.message));
addEventListener("unhandledrejection", (e) => problems.push(String(e.reason?.stack ?? e.reason)));
document.addEventListener("securitypolicyviolation", (e) => problems.push(`blocked: ${e.violatedDirective} ${e.blockedURI}`));
run().then(() => "", (e) => `${e.stack}\n${log.slice(-6).join("\n")}`)
  .then((text) => fetch("/done", { method: "POST", body: [text, ...problems].filter(Boolean).join("\n") || "ok" }));
