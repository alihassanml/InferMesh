"use strict";

// Text from the model or the server is only ever set with textContent.

const $ = (id) => document.getElementById(id);
let apiKey = sessionStorage.getItem("infermesh-key") || "";

async function api(path, options = {}) {
  const headers = { ...options.headers };
  if (apiKey) headers.Authorization = "Bearer " + apiKey;
  const response = await fetch(path, { ...options, headers });
  if (response.status === 401) $("keybar").hidden = false;
  return response;
}

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

/** Sends one streaming request. Calls onText for each piece of the answer. */
async function streamChat(model, messages, maxTokens, signal, onText) {
  const started = performance.now();
  const response = await api("/v1/chat/completions", {
    method: "POST",
    signal,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ model, messages, stream: true, max_tokens: maxTokens }),
  });
  if (!response.ok) {
    const body = await response.json().catch(() => ({}));
    const error = new Error(body.error?.message || "HTTP " + response.status);
    error.code = body.error?.code || "http_" + response.status;
    throw error;
  }

  const result = {
    queueMs: Number(response.headers.get("x-queue-wait-ms") || 0),
    firstMs: null,
    totalMs: 0,
    pieces: 0,
    finish: null,
  };
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let complete = false;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    const lines = buffer.split("\n");
    buffer = lines.pop();
    for (const line of lines) {
      if (!line.startsWith("data:")) continue;
      const data = line.slice(5).trim();
      if (data === "[DONE]") {
        complete = true;
        continue;
      }
      const event = JSON.parse(data);
      if (event.error) {
        const error = new Error(event.error.message);
        error.code = event.error.code;
        throw error;
      }
      const choice = event.choices?.[0];
      const text = choice?.delta?.content;
      if (text) {
        result.firstMs ??= performance.now() - started;
        result.pieces += 1;
        onText(text);
      }
      if (choice?.finish_reason) result.finish = choice.finish_reason;
    }
  }
  if (!complete) throw new Error("The answer was cut off.");
  result.totalMs = performance.now() - started;
  return result;
}

const limit = (input, fallback) => {
  const value = Math.floor(Number(input.value));
  const max = Number(input.max) || value;
  return value >= 1 ? Math.min(value, max) : fallback;
};

const seconds = (ms) => (ms === null ? "-" : (ms / 1000).toFixed(2) + " s");

// Tabs.
for (const button of document.querySelectorAll("nav button")) {
  button.addEventListener("click", () => {
    for (const other of document.querySelectorAll("nav button")) {
      other.classList.toggle("on", other === button);
      $(other.dataset.tab).hidden = other !== button;
    }
  });
}

// Models and readiness.
async function loadModels() {
  const response = await api("/v1/models");
  if (!response.ok) return;
  const { data } = await response.json();
  const chosen = $("model").value;
  $("model").replaceChildren(...data.map((model) => new Option(model.id, model.id)));
  if (data.some((model) => model.id === chosen)) $("model").value = chosen;
}

async function checkReady() {
  let ready = false;
  try {
    ready = (await fetch("/health/ready")).ok;
  } catch {
    // The gateway is not running.
  }
  $("ready").textContent = ready ? "ready" : "not ready";
  $("ready").className = "badge " + (ready ? "good" : "bad");
  if (ready && !$("model").options.length) loadModels().catch(() => {});
}

$("keybar").addEventListener("submit", (event) => {
  event.preventDefault();
  apiKey = $("key").value;
  sessionStorage.setItem("infermesh-key", apiKey);
  $("key").value = "";
  $("keybar").hidden = true;
  loadModels().catch(() => {});
});

// Chat.
let turns = [];
let chatAbort = null;

function addMessage(role, text) {
  const box = element("div", undefined, "message " + role);
  const body = element("div", text, "body");
  const note = element("div", "", "note");
  box.append(body, note);
  $("log").append(box);
  $("log").scrollTop = $("log").scrollHeight;
  return { body, note };
}

async function send() {
  const text = $("text").value.trim();
  const model = $("model").value;
  if (!text || chatAbort) return;
  if (!model) {
    addMessage("assistant", "No model is available. Is the model server running?");
    return;
  }
  $("text").value = "";
  addMessage("user", text);
  const answer = addMessage("assistant", "");
  answer.note.textContent = "waiting…";
  const messages = [...turns, { role: "user", content: text }];
  const abort = new AbortController();
  chatAbort = abort;
  $("go").disabled = true;
  $("stop").hidden = false;

  let received = "";
  const keep = () => {
    if (received) turns = [...messages, { role: "assistant", content: received }];
  };
  try {
    const result = await streamChat(model, messages, limit($("max"), 512), abort.signal, (piece) => {
      const log = $("log");
      const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
      received += piece;
      answer.body.textContent = received;
      answer.note.textContent = "answering…";
      if (atEnd) log.scrollTop = log.scrollHeight;
    });
    keep();
    if (!received) {
      answer.body.textContent = "(empty answer: the model may have used all its tokens thinking)";
    }
    answer.note.textContent =
      `first word ${seconds(result.firstMs)} · total ${seconds(result.totalMs)}` +
      ` · ${result.pieces} tokens · waited ${result.queueMs} ms` +
      (result.finish === "length" ? " · cut at max tokens" : "");
  } catch (error) {
    if (abort.signal.aborted) {
      keep();
      answer.note.textContent = "stopped";
    } else {
      answer.note.textContent = error.message;
      answer.note.classList.add("bad");
    }
  } finally {
    // "New chat" may already have started something else.
    if (chatAbort === abort) {
      chatAbort = null;
      $("go").disabled = false;
      $("stop").hidden = true;
    }
  }
}

$("send").addEventListener("submit", (event) => {
  event.preventDefault();
  send();
});
$("text").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    send();
  }
});
$("stop").addEventListener("click", () => chatAbort?.abort());
$("clear").addEventListener("click", () => {
  chatAbort?.abort();
  chatAbort = null;
  turns = [];
  $("log").replaceChildren();
  $("go").disabled = false;
  $("stop").hidden = true;
});

// Dashboard.
const points = [];

function card(label, value) {
  const node = element("div", undefined, "card");
  node.append(element("b", String(value)), element("span", label));
  return node;
}

function drawGraph() {
  const peak = Math.max(1, ...points.flatMap((p) => [p.running, p.waiting]));
  const line = (name) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
    node.setAttribute("class", name);
    node.setAttribute(
      "points",
      points.map((p, i) => `${(i * 600) / 59},${115 - (p[name] / peak) * 110}`).join(" "),
    );
    return node;
  };
  $("graph").replaceChildren(line("running"), line("waiting"));
  $("peak").textContent = "· top of graph: " + peak;
}

async function refreshDashboard() {
  const response = await api("/v1/status");
  if (!response.ok) return;
  const status = await response.json();
  const totals = status.totals;
  const average = (histogram) =>
    seconds(histogram.average_seconds === null ? null : histogram.average_seconds * 1000);
  const running = status.workers.reduce((sum, worker) => sum + worker.active, 0);

  $("about").textContent =
    `Version ${status.version} · backend ${status.backend} · policy ${status.policy}` +
    ` · ${status.slots_per_worker} at once per server`;
  $("cards").replaceChildren(
    card("running now", running),
    card(`waiting (line holds ${status.queue_size})`, status.queue_depth),
    card("succeeded", totals.requests.succeeded),
    card("failed", totals.requests.failed),
    card("timed out", totals.requests.timed_out),
    card("rejected", totals.requests.rejected),
    card("cancelled", totals.requests.cancelled),
    card("retries", totals.retries),
    card("average first word", average(totals.first_token)),
    card("average request", average(totals.duration)),
  );
  $("workers").replaceChildren(
    ...status.workers.map((worker, number) => {
      const row = element("tr");
      row.append(
        element("td", String(number + 1)),
        element("td", worker.usable ? "usable" : "not usable"),
        element("td", `${worker.active} of ${status.slots_per_worker}`),
        element("td", String(worker.outstanding_tokens)),
      );
      return row;
    }),
  );
  points.push({ running, waiting: status.queue_depth });
  if (points.length > 60) points.shift();
  drawGraph();
}

// Speed test.
let speedAbort = null;
let samples = [];

function testPrompt(number) {
  const long =
    "A gateway receives requests, checks them, puts them in a waiting line and sends each one to a model server. ";
  return [
    `Request ${number}. Say hello in one short sentence.`,
    `Request ${number}. Explain in a few sentences why the sky looks blue.`,
    `Request ${number}. Sum up this text in one sentence: ${long.repeat(20)}`,
  ][number % 3];
}

/** Nearest-rank percentile. */
function percentile(values, percent) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.max(1, Math.ceil((percent / 100) * sorted.length)) - 1];
}

async function runLevel(model, requests, concurrency, maxTokens, signal) {
  const level = [];
  let next = 0;
  const started = performance.now();
  const worker = async () => {
    while (next < requests && !signal.aborted) {
      const number = next++;
      const sent = performance.now();
      const sample = { concurrency, number, outcome: "ok", queueMs: "", firstMs: null, pieces: 0 };
      try {
        const messages = [{ role: "user", content: testPrompt(number) }];
        Object.assign(sample, await streamChat(model, messages, maxTokens, signal, () => {}));
      } catch (error) {
        if (signal.aborted) return;
        sample.outcome = error.code || "failed";
      }
      sample.totalMs = performance.now() - sent;
      level.push(sample);
      $("progress").textContent = `${concurrency} at once: ${level.length} of ${requests} done`;
    }
  };
  await Promise.all(Array.from({ length: concurrency }, worker));
  return { level, wallMs: performance.now() - started };
}

function resultRow(concurrency, { level, wallMs }) {
  const ok = level.filter((s) => s.outcome === "ok");
  const first = ok.map((s) => s.firstMs).filter((v) => v !== null);
  const total = ok.map((s) => s.totalMs);
  const tokens = ok.reduce((sum, s) => sum + s.pieces, 0);
  const row = element("tr");
  const values = [
    concurrency,
    ok.length,
    level.length - ok.length,
    seconds(percentile(first, 50)),
    seconds(percentile(first, 95)),
    seconds(percentile(total, 50)),
    seconds(percentile(total, 95)),
    (tokens / (wallMs / 1000)).toFixed(1),
  ];
  row.append(...values.map((value) => element("td", String(value))));
  return row;
}

async function runSpeedTest() {
  const model = $("model").value;
  const levels = $("levels")
    .value.split(/[,\s]+/)
    .map(Number)
    .filter((n) => Number.isInteger(n) && n >= 1)
    .map((n) => Math.min(n, 6));
  if (!model || !levels.length) {
    $("progress").textContent = model ? "Give a number such as 1,4." : "No model is available.";
    return;
  }
  const requests = limit($("requests"), 10);
  const maxTokens = limit($("speedmax"), 64);
  const abort = new AbortController();
  speedAbort = abort;
  samples = [];
  $("results").replaceChildren();
  $("run").disabled = true;
  $("halt").hidden = false;
  $("save").hidden = true;
  try {
    for (const concurrency of levels) {
      $("progress").textContent = `${concurrency} at once: starting…`;
      const done = await runLevel(model, requests, concurrency, maxTokens, abort.signal);
      samples.push(...done.level);
      if (abort.signal.aborted) break;
      $("results").append(resultRow(concurrency, done));
    }
    const failed = samples.filter((s) => s.outcome !== "ok");
    $("progress").textContent = abort.signal.aborted
      ? "Stopped."
      : "Finished." + (failed.length ? ` First failure: ${failed[0].outcome}.` : "");
  } finally {
    speedAbort = null;
    $("run").disabled = false;
    $("halt").hidden = true;
    $("save").hidden = !samples.length;
  }
}

$("run").addEventListener("click", runSpeedTest);
$("halt").addEventListener("click", () => speedAbort?.abort());
$("save").addEventListener("click", () => {
  const lines = samples.map((s) =>
    [
      s.concurrency,
      s.number,
      s.outcome,
      s.queueMs,
      s.firstMs === null ? "" : Math.round(s.firstMs),
      Math.round(s.totalMs),
      s.pieces,
    ].join(","),
  );
  const text = ["concurrency,request,outcome,queue_wait_ms,first_token_ms,total_ms,pieces", ...lines];
  const link = element("a");
  link.href = URL.createObjectURL(new Blob([text.join("\n") + "\n"], { type: "text/csv" }));
  link.download = "speed-test.csv";
  link.click();
  URL.revokeObjectURL(link.href);
});

// Regular updates. The dashboard rests during a speed test, because a browser
// has only a few connections to use.
checkReady();
loadModels().catch(() => {});
setInterval(() => {
  if (!speedAbort) checkReady();
}, 5000);
setInterval(() => {
  if (!speedAbort && !document.hidden) refreshDashboard().catch(() => {});
}, 2000);
refreshDashboard().catch(() => {});
