# Architecture

## Components

```mermaid
flowchart LR
    subgraph clients["Clients"]
        web["Web page<br/>chat, dashboard, speed test"]
        app["Your app or curl"]
        load["loadtest program"]
    end

    subgraph gateway["InferMesh, port 8080"]
        api["HTTP API<br/>key and input checks"]
        line["Waiting line<br/>limited size"]
        sched["Scheduler<br/>routing policy"]
        adapter["Server adapter<br/>streaming"]
        health["Health checks<br/>circuit breaker"]
        metrics["Metrics and status"]
    end

    subgraph servers["Model servers"]
        s1["Magnitude or Ollama"]
        s2["More servers<br/>optional"]
    end

    hw["GPU or CPU"]

    web --> api
    app --> api
    load --> api
    api --> line --> sched --> adapter
    adapter --> s1 --> hw
    adapter -.-> s2
    health -.-> sched
    health -.->|checks every 5 s| s1
    api -.-> metrics
    metrics -.-> web
```

The gateway does not run a model itself. A model server does that.

## Life of a request

### Pipeline

```mermaid
flowchart TD
    start(["Request arrives"]) --> key{"API key right?<br/>only if one is set"}
    key -- no --> e401["401 invalid_api_key"]
    key -- yes --> valid{"Valid JSON, known fields,<br/>not too large?"}
    valid -- no --> e400["400, 413 or 415"]
    valid -- yes --> model{"A usable server<br/>has this model?"}
    model -- "unknown model" --> e404["404 model_not_found"]
    model -- "none usable" --> e503["503 no_eligible_worker"]
    model -- yes --> slot{"Free slot?"}
    slot -- yes --> pick["Policy picks a server"]
    slot -- no --> room{"Room in the line?"}
    room -- no --> full["503 queue_full"]
    room -- yes --> wait["Wait in line"]
    wait -- "slot opens" --> pick
    wait -- "waited too long" --> late["503 queue_timeout"]
    pick --> ask["Call the model server"]
    ask --> first{"First piece<br/>of the answer?"}
    first -- "temporary failure,<br/>retry left" --> model
    first -- "failed or too slow" --> e5xx["502, 503 or 504"]
    first -- yes --> stream["Pass the answer on,<br/>piece by piece"]
    stream --> done(["Count the result and free the slot"])
```

A retry happens **only before any part of the answer has reached the client**, so an answer
is never repeated or mixed.

### One streaming request

```mermaid
sequenceDiagram
    participant C as Client
    participant G as InferMesh
    participant S as Model server

    C->>G: POST /v1/chat/completions
    G->>G: check key and request
    G->>G: wait for a slot, pick a server
    G->>S: send the request
    alt server cannot be reached
        S--xG: no answer
        G->>G: short pause
        G->>S: try once more, on another server if one is free
    end
    S-->>G: first piece
    G-->>C: first piece
    loop until the answer is complete
        S-->>G: next piece
        G-->>C: next piece
    end
    G-->>C: data [DONE]
    G->>G: free the slot, update metrics
    Note over C,S: If the client leaves, InferMesh closes the connection to the server
```

### Request states

Every request ends in exactly one final state, which is what the metrics count.

```mermaid
stateDiagram-v2
    [*] --> Received
    Received --> Validating
    Validating --> Admitted
    Validating --> Rejected
    Admitted --> Queued
    Admitted --> Rejected
    Queued --> Dispatched
    Dispatched --> Queued: retry
    Dispatched --> Streaming
    Streaming --> Succeeded
    Succeeded --> [*]
    Rejected --> [*]
```

From any state that is not final, a request can also end as `Failed`, `TimedOut`,
`Cancelled` or `ShuttingDown`.

## Circuit breaker

A server that keeps failing gets a rest, so requests are not thrown at it.

```mermaid
stateDiagram-v2
    state "In use" as Closed
    state "Resting" as Open
    state "One trial request" as HalfOpen
    [*] --> Closed
    Closed --> Open: 3 failures in a row
    Open --> HalfOpen: after 30 seconds
    HalfOpen --> Closed: trial succeeds
    HalfOpen --> Open: trial fails
```

## Routing policies

Routing matters only with **two or more** model servers. Choose with `INFERMESH_POLICY`.

```mermaid
flowchart LR
    req["New request"] --> p{"Which policy?"}
    p -- "round-robin" --> rr["Next server in turn"]
    p -- "least-in-flight" --> lif["Server with the fewest<br/>running requests"]
    p -- "workload-aware" --> wa["Lowest estimated finish:<br/>(unfinished tokens + new cost) / speed"]
```

`least-in-flight` is the default. For `workload-aware`, the cost of a request is
`0.2 × input tokens + expected output tokens`, and each server's speed is learned from
finished answers.

## Project layout

| Path | What is inside |
|---|---|
| `src/server.rs` | HTTP routes, key check, retries |
| `src/scheduler.rs` | Waiting line, slots, health, circuit breaker |
| `src/policy.rs` | The three routing policies |
| `src/stream.rs` | Sending answers piece by piece |
| `src/state.rs` | Request states |
| `src/backend/` | Fake server and OpenAI-compatible adapter |
| `src/metrics.rs` | Counters and timings |
| `src/sim.rs`, `src/bin/bench.rs` | Simulator and routing comparison |
| `src/loadtest.rs`, `src/bin/loadtest.rs` | Speed test for real servers |
| `src/web.rs`, `web/` | Web page |
| `tests/` | Tests with fake servers |
| `scripts/` | Start script for Magnitude on Windows |
| `examples/` | Small client examples |
| `docs/` | Documentation |
| `results/simulation/` | Simulated routing comparison and report |
