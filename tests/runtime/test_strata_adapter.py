"""GPU-free tests for the prepared Strata adapter boundaries."""
import importlib
import json
import os
from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "runtime_adapters"))
from strata_count import ChatCounter
from strata_http import AdapterSurface
from strata_server import configure
from strata_engine import EngineGuard, ProcessIdentity


def counter_fixture():
    observed = {}

    def encode(messages, tools, kwargs, *, store):
        observed.update(messages=messages, tools=tools, kwargs=kwargs, store=store)
        return [1, 2, 3]

    service = SimpleNamespace(
        with_shared=lambda request, api: {**request, "reasoning_effort": "high"},
        reasoning_budget=lambda request: None,
        encode_prompt=encode, engine=object(),
        tok=SimpleNamespace(tokens=[0] * 10, encode=lambda text, parse_special: [8, 9]),
    )
    runtime = SimpleNamespace(
        openai_to_messages=lambda req: (req["messages"], req.get("tools"), req.get("chat_template_kwargs", {})),
        tool_choice_of=lambda choice: (choice, None),
        forced_call=lambda choice, tools: "prefix" if choice == "required" else None,
        prepare_format=lambda form, messages: ([*messages, {"role": "system", "content": "schema"}], form),
        stop_strings=lambda request: None, check_request_sampling=lambda request: None,
        bias_api=SimpleNamespace(validate_request=lambda *args: None), CTX_SLACK=8,
        images_of=lambda messages: [],
    )
    return ChatCounter(service, runtime), observed


def test_exact_counter_keeps_schema_and_template_controls_without_cache_storage():
    counter, observed = counter_fixture()
    request = {"messages": [{"role": "user", "content": "neutral"}],
               "response_format": {"type": "json_object"},
               "chat_template_kwargs": {"enable_thinking": False}}
    assert counter.count(request) == {"input_tokens": 3, "context_reserve_tokens": 8}
    assert observed["messages"][-1]["content"] == "schema"
    assert observed["kwargs"] == {"enable_thinking": False}
    assert observed["store"] is False
    assert len(request["messages"]) == 1


def test_forced_tool_prefix_is_counted_when_thinking_is_disabled():
    counter, observed = counter_fixture()
    request = {"messages": [{"role": "user", "content": "neutral"}],
               "tools": [{"name": "probe"}], "tool_choice": "required",
               "chat_template_kwargs": {"enable_thinking": False}}
    assert counter.count(request)["input_tokens"] == 5
    request["chat_template_kwargs"] = {}
    assert counter.count(request)["input_tokens"] == 3
    request["tool_choice"] = "none"
    counter.count(request)
    assert observed["tools"] is None


@pytest.mark.parametrize("addition", [
    {"strata_mcp": True}, {"strata_prefix": {"tokens": 1}},
    {"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "x"}}]}]},
])
def test_counter_rejects_unsupported_side_effecting_or_media_content(addition):
    counter, _ = counter_fixture()
    with pytest.raises(ValueError):
        counter.count({"messages": [{"role": "user", "content": "neutral"}], **addition})


def test_schema_with_tools_is_rejected_without_generation():
    counter, _ = counter_fixture()
    with pytest.raises(ValueError, match="with tools"):
        counter.count({"messages": [{"role": "user", "content": "neutral"}],
                       "tools": [{"name": "probe"}], "response_format": {"type": "json_object"}})


def test_adapter_does_not_expose_mutable_upstream_controls(tmp_path):
    class Handler:
        do_GET = lambda self: None
        do_POST = lambda self: None
        _json = lambda self, code, body: setattr(self, "response", (code, body))
        _body = lambda self: b"{}"
    runtime = SimpleNamespace(make_handler=lambda service: Handler, EngineDied=RuntimeError)
    engine = running_engine()
    service = SimpleNamespace(engine=engine, shared={"temperature": 99}, shared_path="mutable")
    AdapterSurface(runtime, tmp_path / "config").install()
    handler_type = runtime.make_handler(service)
    assert service.shared == {} and service.shared_path is None
    handler = handler_type()
    handler.path = "/config"
    handler.do_POST()
    assert handler.response[0] == 404
    handler.path = "/v1/responses"
    handler.do_POST()
    assert handler.response[0] == 404
    engine.proc.poll = lambda: 1
    for route in ("/v1/chat/completions", "/rackai/input-tokens"):
        handler.path = route
        handler.do_POST()
        assert handler.response[0] == 503


@pytest.mark.parametrize("configured, expected", [(None, 1), (32, 32)])
def test_managed_body_budget_preserves_default_and_allows_scoped_envelope(
    tmp_path, monkeypatch, configured, expected
):
    config = tmp_path / "config.json"
    values = {"gpu": [], "parallel": 1, "args": ["--layer-split", "18"]}
    if configured is not None:
        values["rackai_max_body_mib"] = configured
    config.write_text(json.dumps(values))
    monkeypatch.setenv("RACK_RUNTIME_ACTIVATION", "test")
    monkeypatch.setenv("CUDA_VISIBLE_DEVICES", "GPU-one,GPU-two")
    monkeypatch.setattr(sys, "path", sys.path.copy())
    monkeypatch.setattr(sys, "argv", sys.argv.copy())
    runtime = SimpleNamespace(CTX_SLACK=8, make_handler=lambda service: None)
    structured = SimpleNamespace(jsonschema_modules=lambda: object())
    monkeypatch.setattr(importlib, "import_module", lambda name: {
        "serve.server": runtime, "serve.structured": structured,
    }[name])
    configure(["--runtime-root", str(tmp_path), "--config", str(config)])
    assert runtime.body_limit() == expected * 1024 * 1024


def test_startup_requires_managed_activation_before_importing_runtime(tmp_path, monkeypatch):
    config = tmp_path / "config.json"
    config.write_text("{}")
    monkeypatch.delenv("RACK_RUNTIME_ACTIVATION", raising=False)
    with pytest.raises(ValueError, match="activation"):
        configure(["--runtime-root", str(tmp_path), "--config", str(config)])


def running_engine():
    return SimpleNamespace(proc=SimpleNamespace(pid=os.getpid(), poll=lambda: None), alive=lambda: True)


def test_engine_guard_preserves_initial_process_and_denies_native_restart():
    engine = running_engine()
    guard = EngineGuard(engine, SimpleNamespace(EngineDied=RuntimeError))
    guard.check(engine)
    for action in (engine.restart, engine.unload):
        with pytest.raises(RuntimeError, match="new RackAI activation"):
            action()
    replacement = running_engine()
    with pytest.raises(RuntimeError, match="generation changed"):
        guard.check(replacement)


def test_engine_guard_rejects_exit_pid_reuse_and_unready_initial_engine(monkeypatch):
    engine = running_engine()
    guard = EngineGuard(engine, SimpleNamespace(EngineDied=RuntimeError))
    engine.proc.poll = lambda: 1
    with pytest.raises(RuntimeError, match="no longer available"):
        guard.check(engine)
    engine.proc.poll = lambda: None
    changed = ProcessIdentity(engine.proc.pid, guard.identity.start + "-changed")
    monkeypatch.setattr(ProcessIdentity, "read", classmethod(lambda cls, process: changed))
    with pytest.raises(RuntimeError, match="generation changed"):
        guard.check(engine)
    engine.alive = lambda: False
    with pytest.raises(ValueError, match="not become ready"):
        EngineGuard(engine, SimpleNamespace(EngineDied=RuntimeError))


def test_mini_prime_managed_profile():
    import hashlib

    root = Path(__file__).resolve().parents[2]
    profiles = root / "config/runtime/profiles"
    prime = json.loads((profiles / "prime-brain.json").read_text())
    mini = json.loads((profiles / "mini-prime.json").read_text())
    config = root / "runtime_adapters/strata-mini-prime.json"
    engine = json.loads(config.read_text())
    assert mini["tag"] == engine["aliases"][0] == "mini-prime"
    assert mini["resources"] == ["gpu-4060ti", "gpu-2060"]
    assert mini["device_mib"] == {"gpu-4060ti": 15800, "gpu-2060": 5700}
    assert mini["args"][0] == prime["args"][0]
    assert mini["model"] == prime["model"] == engine["model_name"]
    pins = {item["path"]: item["sha256"] for item in mini["launch"]["file_pins"]}
    path = mini["args"][mini["args"].index("--config") + 1]
    assert pins[path] == hashlib.sha256(config.read_bytes()).hexdigest()
    for tag in ("mini-prime", "prime-brain"):
        arguments = json.loads((config.parent / f"strata-{tag}.json").read_text())["args"]
        assert arguments.count("--vision") == 1
        assert arguments.index("--vision") + 1 == arguments.index("--mtp")
    arguments = [arg for arg in engine["args"] if arg != "--vision"]
    options = dict(zip(arguments[::2], arguments[1::2], strict=True))
    assert options["--layer-split"] == engine["layer_split"] == "30"
    assert mini["context_tokens"] == int(options["--max-context"]) == 524288
    assert mini["max_input_tokens"] + mini["context_reserve_tokens"] + 1 == 524288
    assert mini["max_output_tokens"] == 65536
    assert mini["endpoint"] == f"http://127.0.0.1:{engine['port']}"
