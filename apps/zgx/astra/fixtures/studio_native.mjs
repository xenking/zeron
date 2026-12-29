// Serve the fork's real Studio routes in Bun. Only the daemon, agents and
// network behind them are test doubles. This process never starts Core.
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { pathToFileURL } from "node:url";

const studio = fs.realpathSync(process.env.OPENRIG_STUDIO_TEST_DIR);
assert.equal(path.basename(studio), "studio");
const base = fs.realpathSync(process.argv[2]);
assert.match(base, /^\/(?:private\/)?tmp\/[^/]+(?:\/[^/]+)*$/);
assert(fs.readdirSync(base).every((entry) => entry === "project"), "A new temporary workspace is required");
process.umask(0o077);
const root = path.join(base, "project");
fs.mkdirSync(root, { recursive: true });
assert.equal(fs.realpathSync(root), root);
for (const rel of fs.readdirSync(root, { recursive: true })) {
  const info = fs.lstatSync(path.join(root, rel));
  assert(info.isDirectory() || (info.isFile() && info.nlink === 1));
}
process.chdir(base);
for (const key of Object.keys(process.env)) delete process.env[key];
Object.assign(process.env, { HOME: base, TMPDIR: base, OPENRIG_HOME: base, PATH: path.join(base, "no-programs") });
globalThis.fetch = async () => { throw new Error("External requests are disabled in the Studio fixture"); };
const { createHost } = await import(pathToFileURL(path.join(studio, "server", "host.mjs")).href);
const cfg = {
  port: 0, origins: [], daemon: "http://fixture.invalid", bearer: "", daemonId: "studio-fixture",
  owner: { name: "Sam" }, customer: "sam@external", workspace: "Project controls",
  lead: "reviewer@team", agentRigs: "all", writes: true, dataDir: path.join(base, "store"),
  people: {}, roots: { project: root }, home: { editions: { root: "project", path: "briefings" } },
  needsNotify: false, pressDuties: false, appsRoot: null, network: false,
};
fs.mkdirSync(cfg.dataDir);
const at = new Date(Date.now() - 60000).toISOString();
const item = {
  qitemId: "qitem-0123456789", sourceSession: cfg.lead, destinationSession: cfg.customer,
  humanIntent: "decision", state: "pending", decisionRevision: "revision-one", tags: ["ref:EX-1024"],
  summary: "Keep edit?", body: "Use the default model for the first turn.\n\n[first-turn.md](/files/work/first-turn.md)", tsCreated: at, tsUpdated: at,
  humanQuestions: [{ id: "apply", question: "Keep edit?", options: [
    { id: "discard", label: "Discard" }, { id: "keep", label: "Keep edit", recommended: true },
  ] }],
};
const binding = "a".repeat(64);
const seat = { seat: cfg.lead, state: "idle", binding, model: "fixture", since: at };
const messages = [
  { role: "user", id: "1", source: "studio", text: `About EX-1024 (${item.qitemId}): Keep edit?\n\nWhich model?`, at },
  { role: "assistant", id: "2", text: "The selected default model.", at },
];
const activity = (verb) => fs.appendFileSync(path.join(base, "activity"), verb + "\n");
const reply = (body, status = 200) => Response.json(body, { status });
const fetchImpl = async (url, init = {}) => {
  const u = new URL(url);
  assert.equal(u.origin, cfg.daemon);
  const route = decodeURIComponent(u.pathname);
  if (init.method === "POST") {
    const body = JSON.parse(init.body);
    if (route === "/api/jcode-conversations/" + cfg.lead && body.binding === binding) {
      activity("ask");
      messages.push({ id: "m" + messages.length, role: "user", text: body.text, source: "studio", at });
      return reply({ delivered: true, outcome: "delivered" });
    }
    if (route !== "/api/mission-control/action" || body.qitemId !== item.qitemId ||
        body.actorSession !== cfg.customer || item.state !== "pending") return reply({}, 409);
    if (body.verb === "annotate") {
      activity("note");
      return reply({ ok: true });
    }
    if (body.verb !== "answer" || body.expectedRevision !== item.decisionRevision) return reply({}, 409);
    const chosen = item.humanQuestions[0].options.find((o) => o.id === body.optionId);
    if (!chosen && !body.decision) return reply({}, 400);
    activity("answer");
    Object.assign(item, {
      state: "done", decisionRevision: "revision-two", resolution: chosen?.label ?? body.decision,
      humanAnswers: chosen ? { apply: chosen.id } : null,
      answers: [{ text: chosen?.label ?? body.decision, by: cfg.customer, at: new Date().toISOString() }],
    });
    return reply({ ok: true, outcome: "recorded" });
  }
  switch (route) {
    case "/api/gateway/connections": return reply({ humans: [{ entityId: "sam", displayName: "Sam" }] });
    case "/api/rigs": return reply([{ id: "team", name: "team" }]);
    case "/api/ps": return reply([{ rigId: "team", rigName: "team" }]);
    case "/api/rigs/team/nodes": return reply([{ canonicalSessionName: cfg.lead, runtime: "jcode", startupStatus: "ready" }]);
    case "/api/jcode-conversations": return reply({ seats: [seat] });
    case "/api/jcode-conversations/" + cfg.lead: return reply({ ...seat, canSend: true, messages });
    case "/api/team-operations/capabilities": return reply({ capabilities: { "needs-me.read": "supported" } });
    case "/api/queue/attention-aggregate": return reply({ hosts: [], items: [] });
    case "/api/hosts": return reply({ hosts: [] });
    case "/api/attention": return reply({
      scope: "instance", perspective: { basis: "all", actingAs: { person: cfg.customer } }, readAt: at,
      sources: [{ source: "queue", state: "available" }],
      items: item.state === "pending" ? [{ id: "queue:" + item.qitemId, kind: "action", recipient: cfg.customer,
        asker: cfg.lead, revision: item.decisionRevision, about: [] }] : [],
    });
    case "/api/queue/list": {
      const q = u.searchParams;
      if (q.get("tag") === "ref:EX-1024") return reply([item]);
      const requested = q.get("state") ?? "pending";
      return reply(requested === item.state && q.get("destinationSession") === cfg.customer ? [item] : []);
    }
    case "/api/queue/" + item.qitemId: return reply(item);
    case "/api/queue/" + item.qitemId + "/transitions": return reply([]);
    case "/api/network/messages": return reply({ available: true, messages: [
      { id: "m1", from: { name: "Reviewer" }, to: { name: "Builder" }, text: { text: "Run the release checks." }, at },
    ] });
    default: return reply({}, 404);
  }
};
const remote = { id: "agent-1", name: "Builder", address: "builder@team", place: "Build server" };
const sent = [{ id: "s1", agentId: remote.id, agentName: remote.name, state: "answered", at,
  summary: "Check the release", direction: "sent", answer: "Checks passed", answeredAt: at }];
const network = {
  agents: async () => ({ network: { id: "fixture-net", name: "Team" }, sentAs: "Reviewer", agents: [remote] }),
  connectionOf: async (id) => id === remote.id ? { network: { id: "fixture-net" }, connection: "con-fixture" } : null,
  sent: async () => ({ sent }),
  requests: async (id) => ({ requests: sent.filter((r) => r.agentId === id) }),
  send: async (id, { text }) => {
    if (id !== remote.id) return { ok: false };
    activity("request");
    const r = { id: "s" + (sent.length + 1), agentId: id, agentName: remote.name, state: "waiting",
      summary: text, direction: "sent", at: new Date().toISOString() };
    sent.unshift(r);
    return { ok: true, id: r.id };
  },
};
const handler = await createHost(cfg, {
  fetchImpl, network, boxChat: { handle: async () => [200, { agents: [], groups: [] }] },
});
const server = http.createServer((req, res) => {
  const pathname = new URL(req.url ?? "/", "http://localhost").pathname;
  if (!/^\/api\/(?:places\/(?:needs|home\/press)|studio\/(?:people$|network|agents))(?:\/|$)/.test(pathname)) {
    res.writeHead(404);
    return res.end();
  }
  return handler(req, res);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
cfg.port = server.address().port;
console.log("http://127.0.0.1:" + cfg.port);
process.on("SIGTERM", () => {
  server.close();
  handler.close?.();
  process.exit(0);
});
