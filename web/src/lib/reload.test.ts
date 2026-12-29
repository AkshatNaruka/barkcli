import { afterEach, expect, it, vi } from "vitest";
import { connectWs } from "./api";

const connections: FakeSocket[] = [];
class FakeSocket {
  onmessage?: (e: { data: string }) => void;
  onclose?: () => void;
  constructor() { connections.push(this); }
  close = vi.fn(() => this.onclose?.());
  reload() { this.onmessage?.({ data: JSON.stringify({type: "reload", version: 7}) }); }
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  connections.length = 0;
});

it("shares one watch, reconnects only while mounted and ignores old sockets", () => {
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", FakeSocket);
  const a = vi.fn(), b = vi.fn();
  const leaveA = connectWs(a), leaveB = connectWs(b);
  expect(connections).toHaveLength(1);
  for (let i = 0; i < 2; i++) {
    window.dispatchEvent(new MessageEvent("message", { data: { type: "load", yaml: "" } }));
  }
  expect(a).not.toHaveBeenCalled();
  connections[0].reload();
  expect(a).toHaveBeenCalledWith(7);
  expect(b).toHaveBeenCalledWith(7);
  leaveA();
  expect(connections[0].close).not.toHaveBeenCalled();
  connections[0].close();
  vi.advanceTimersByTime(3000);
  expect(connections).toHaveLength(2);
  connections[0].reload();
  connections[1].reload();
  expect(a).toHaveBeenCalledTimes(1);
  expect(b).toHaveBeenCalledTimes(2);
  connections[1].close();
  leaveB();
  vi.advanceTimersByTime(6000);
  expect(connections).toHaveLength(2);
  const leave = connectWs(a);
  leave();
  expect(connections[2].close).toHaveBeenCalledOnce();
  vi.advanceTimersByTime(6000);
  expect(connections).toHaveLength(3);
});
