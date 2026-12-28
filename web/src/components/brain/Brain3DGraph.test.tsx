import React, { Profiler } from "react";
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act } from "@testing-library/react";
import * as THREE from "three";
import { Brain3DGraph } from "./Brain3DGraph";
import type { BrainNode, BrainEdge } from "../../lib/api";

interface MockGraphState {
  graphData: { nodes: any[]; links: any[] };
  camera: THREE.PerspectiveCamera;
  controls: {
    enableDamping: boolean;
    dampingFactor: number;
    autoRotate: boolean;
    autoRotateSpeed: number;
  };
  scene: { add: ReturnType<typeof vi.fn<(...args: any[]) => void>> };
  widthSpy: ReturnType<typeof vi.fn<(w: number) => void>>;
  heightSpy: ReturnType<typeof vi.fn<(h: number) => void>>;
  graphDataSpy: ReturnType<typeof vi.fn<(data?: { nodes: any[]; links: any[] }) => void>>;
  containerEl: HTMLElement | null;
}

const mockGraphState: MockGraphState = {
  graphData: { nodes: [], links: [] },
  camera: new THREE.PerspectiveCamera(60, 800 / 600, 0.1, 2000),
  controls: {
    enableDamping: false,
    dampingFactor: 0,
    autoRotate: false,
    autoRotateSpeed: 0,
  },
  scene: { add: vi.fn<(...args: any[]) => void>() },
  widthSpy: vi.fn<(w: number) => void>(),
  heightSpy: vi.fn<(h: number) => void>(),
  graphDataSpy: vi.fn<(data?: { nodes: any[]; links: any[] }) => void>(),
  containerEl: null,
};

vi.mock("3d-force-graph", () => {
  const createMockGraph = () => {
    return (containerEl: HTMLElement) => {
      mockGraphState.containerEl = containerEl;
      const instance: any = {
        backgroundColor: () => instance,
        showNavInfo: () => instance,
        nodeId: () => instance,
        nodeVal: () => instance,
        nodeLabel: () => instance,
        nodeThreeObject: () => instance,
        nodeThreeObjectExtend: () => instance,
        linkColor: () => instance,
        linkWidth: () => instance,
        linkOpacity: () => instance,
        linkDirectionalParticles: () => instance,
        linkDirectionalParticleSpeed: () => instance,
        linkDirectionalParticleWidth: () => instance,
        linkDirectionalParticleColor: () => instance,
        enableNodeDrag: () => instance,
        warmupTicks: () => instance,
        cooldownTicks: () => instance,
        d3AlphaDecay: () => instance,
        d3VelocityDecay: () => instance,
        onNodeClick: () => instance,
        onNodeHover: () => instance,
        onBackgroundClick: () => instance,
        scene: () => mockGraphState.scene,
        controls: () => mockGraphState.controls,
        camera: () => mockGraphState.camera,
        cameraPosition: vi.fn(),
        zoomToFit: vi.fn(),
        width: (w: number) => {
          mockGraphState.widthSpy(w);
          return instance;
        },
        height: (h: number) => {
          mockGraphState.heightSpy(h);
          return instance;
        },
        graphData: (data?: { nodes: any[]; links: any[] }) => {
          mockGraphState.graphDataSpy(data);
          if (data) {
            mockGraphState.graphData = data;
            return instance;
          }
          return mockGraphState.graphData;
        },
        _destructor: vi.fn(),
      };
      return instance;
    };
  };

  return {
    default: vi.fn(() => createMockGraph()),
  };
});

const SAMPLE_NODES: BrainNode[] = [
  {
    id: "core",
    label: "Core subsystem",
    kind: "subsystem",
    tier: "long_term",
    importance: 0.9,
    access_count: 12,
    tags: ["core"],
    created_at: "2026-01-01T00:00:00Z",
  },
  {
    id: "storage",
    label: "Storage module",
    kind: "module",
    tier: "short_term",
    importance: 0.7,
    access_count: 4,
    tags: ["storage"],
    created_at: "2026-01-01T00:00:00Z",
  },
];

const SAMPLE_EDGES: BrainEdge[] = [
  { from: "core", to: "storage", kind: "contains", weight: 0.9 },
];

describe("Brain3DGraph selection ring", () => {
  let nextRafId = 1;
  let rafQueue: Map<number, FrameRequestCallback>;
  let rafSpy: ReturnType<typeof vi.fn>;
  let cancelRafSpy: ReturnType<typeof vi.fn>;
  let resizeCallbacks: Array<() => void>;

  function setContainerSize(width: number, height: number) {
    const el = mockGraphState.containerEl;
    if (!el) return;
    Object.defineProperty(el, "clientWidth", { configurable: true, value: width });
    Object.defineProperty(el, "clientHeight", { configurable: true, value: height });
  }

  function flushNextFrame(timestamp = 16) {
    const entries = Array.from(rafQueue.entries());
    rafQueue.clear();
    for (const [, cb] of entries) {
      cb(timestamp);
    }
  }

  beforeEach(() => {
    nextRafId = 1;
    rafQueue = new Map();
    resizeCallbacks = [];

    mockGraphState.graphData = { nodes: [], links: [] };
    mockGraphState.containerEl = null;
    mockGraphState.scene.add.mockClear();
    mockGraphState.widthSpy.mockClear();
    mockGraphState.heightSpy.mockClear();
    mockGraphState.graphDataSpy.mockClear();

    const camera = new THREE.PerspectiveCamera(60, 800 / 600, 0.1, 2000);
    camera.position.set(0, 0, 200);
    camera.lookAt(0, 0, 0);
    camera.updateMatrixWorld();
    camera.updateProjectionMatrix();
    mockGraphState.camera = camera;

    rafSpy = vi.fn((cb: FrameRequestCallback) => {
      const id = nextRafId++;
      rafQueue.set(id, cb);
      return id;
    });
    cancelRafSpy = vi.fn((id: number) => {
      rafQueue.delete(id);
    });

    vi.stubGlobal("requestAnimationFrame", rafSpy);
    vi.stubGlobal("cancelAnimationFrame", cancelRafSpy);
    vi.stubGlobal(
      "ResizeObserver",
      class {
        cb: () => void;
        constructor(cb: () => void) {
          this.cb = cb;
          resizeCallbacks.push(cb);
        }
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      }
    );
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("schedules no animation frames when selectedId is null and keeps ring hidden", () => {
    render(
      <Brain3DGraph
        nodes={SAMPLE_NODES}
        edges={SAMPLE_EDGES}
        selectedId={null}
        onSelectNode={vi.fn()}
      />
    );

    expect(rafSpy).not.toHaveBeenCalled();
    const ring = screen.getByTestId("brain-3d-selection-ring");
    expect(ring.style.display).toBe("none");
  });

  it("updates ring via DOM ref with zero extra React renders and zero getBoundingClientRect calls on stationary selection", () => {
    const onRender = vi.fn();
    render(
      <Profiler id="brain-3d" onRender={onRender}>
        <Brain3DGraph
          nodes={SAMPLE_NODES}
          edges={SAMPLE_EDGES}
          selectedId="core"
          onSelectNode={vi.fn()}
        />
      </Profiler>
    );

    setContainerSize(800, 600);
    for (const cb of resizeCallbacks) cb();

    const coreNode = mockGraphState.graphData.nodes.find((n) => n.id === "core");
    coreNode.x = 0;
    coreNode.y = 0;
    coreNode.z = 0;

    const getRectSpy = vi.spyOn(mockGraphState.containerEl!, "getBoundingClientRect");
    const initialRenderCount = onRender.mock.calls.length;
    mockGraphState.graphDataSpy.mockClear();

    // First frame positions and reveals the ring
    act(() => {
      flushNextFrame(16);
    });

    const ring = screen.getByTestId("brain-3d-selection-ring");
    expect(ring.style.display).toBe("");
    // dist = 200 -> size = clamp((400/200)*28, 20, 80) = 56
    expect(ring.style.width).toBe("56px");
    expect(ring.style.height).toBe("56px");
    expect(ring.style.transform).toBe("translate3d(372px, 272px, 0)");

    // Spy on style writes for subsequent stationary frames
    const transformSetter = vi.fn();
    let currentTransform = ring.style.transform;
    Object.defineProperty(ring.style, "transform", {
      configurable: true,
      get: () => currentTransform,
      set: (val: string) => {
        currentTransform = val;
        transformSetter(val);
      },
    });

    // Run 10 stationary frames + sub-0.25px jitter
    act(() => {
      for (let i = 0; i < 10; i++) {
        flushNextFrame(32 + i * 16);
      }
      // Tiny sub-0.25px world movement should still skip DOM writes
      coreNode.x = 0.001;
      flushNextFrame(200);
    });

    expect(onRender.mock.calls.length).toBe(initialRenderCount);
    expect(getRectSpy).not.toHaveBeenCalled();
    expect(mockGraphState.graphDataSpy).not.toHaveBeenCalled();
    expect(transformSetter).not.toHaveBeenCalled();

    // Significant movement should write the updated transform
    act(() => {
      coreNode.x = 40;
      flushNextFrame(216);
    });

    expect(transformSetter).toHaveBeenCalledTimes(1);
    expect(currentTransform).toContain("translate3d(");
    expect(onRender.mock.calls.length).toBe(initialRenderCount);
  });

  it("falls back to clientWidth/clientHeight if selectedId is set before ResizeObserver fires", () => {
    render(
      <Brain3DGraph
        nodes={SAMPLE_NODES}
        edges={SAMPLE_EDGES}
        selectedId="core"
        onSelectNode={vi.fn()}
      />
    );

    // Do NOT fire ResizeObserver; just set clientWidth/clientHeight
    setContainerSize(1000, 500);
    const coreNode = mockGraphState.graphData.nodes.find((n) => n.id === "core");
    coreNode.x = 0;
    coreNode.y = 0;
    coreNode.z = 0;

    act(() => {
      flushNextFrame(16);
    });

    const ring = screen.getByTestId("brain-3d-selection-ring");
    expect(ring.style.display).toBe("");
    // Center of 1000x500 is (500, 250), size = 56 -> translate3d(472px, 222px, 0)
    expect(ring.style.transform).toBe("translate3d(472px, 222px, 0)");
  });

  it("hides the ring and stops the animation loop when selectedId is cleared", () => {
    const { rerender } = render(
      <Brain3DGraph
        nodes={SAMPLE_NODES}
        edges={SAMPLE_EDGES}
        selectedId="core"
        onSelectNode={vi.fn()}
      />
    );

    setContainerSize(800, 600);
    const coreNode = mockGraphState.graphData.nodes.find((n) => n.id === "core");
    coreNode.x = 0;
    coreNode.y = 0;
    coreNode.z = 0;

    act(() => {
      flushNextFrame(16);
    });

    const ring = screen.getByTestId("brain-3d-selection-ring");
    expect(ring.style.display).toBe("");

    const rafCallsBeforeClear = rafSpy.mock.calls.length;

    rerender(
      <Brain3DGraph
        nodes={SAMPLE_NODES}
        edges={SAMPLE_EDGES}
        selectedId={null}
        onSelectNode={vi.fn()}
      />
    );

    expect(cancelRafSpy).toHaveBeenCalled();
    expect(rafSpy.mock.calls.length).toBe(rafCallsBeforeClear);
    expect(rafQueue.size).toBe(0);
    expect(ring.style.display).toBe("none");
  });

  it("hides the ring when the selected node moves behind the camera, has undefined coords, or is filtered out", () => {
    const { rerender } = render(
      <Brain3DGraph
        nodes={SAMPLE_NODES}
        edges={SAMPLE_EDGES}
        selectedId="core"
        onSelectNode={vi.fn()}
      />
    );

    setContainerSize(800, 600);
    const coreNode = mockGraphState.graphData.nodes.find((n) => n.id === "core");
    coreNode.x = 0;
    coreNode.y = 0;
    coreNode.z = 0;

    act(() => {
      flushNextFrame(16);
    });

    const ring = screen.getByTestId("brain-3d-selection-ring");
    expect(ring.style.display).toBe("");

    // Move node behind the camera (camera is at z = 200 looking toward -z)
    coreNode.z = 400;
    act(() => {
      flushNextFrame(32);
    });
    expect(ring.style.display).toBe("none");

    // Move back in front of camera
    coreNode.z = 0;
    act(() => {
      flushNextFrame(48);
    });
    expect(ring.style.display).toBe("");

    // Coordinates undefined
    coreNode.x = undefined;
    act(() => {
      flushNextFrame(64);
    });
    expect(ring.style.display).toBe("none");

    // Restore coordinates and show ring again
    coreNode.x = 0;
    act(() => {
      flushNextFrame(80);
    });
    expect(ring.style.display).toBe("");

    // Filter out selected node ("core" is tier "long_term", filter to "short_term")
    rerender(
      <Brain3DGraph
        nodes={SAMPLE_NODES}
        edges={SAMPLE_EDGES}
        selectedId="core"
        tierFilter="short_term"
        onSelectNode={vi.fn()}
      />
    );

    act(() => {
      flushNextFrame(96);
    });
    expect(ring.style.display).toBe("none");
  });
});
