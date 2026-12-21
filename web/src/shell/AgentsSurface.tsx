import React, { Suspense, lazy, useId } from "react";
import { navigate, useRouteState } from "../lib/hashnav";
import { Tab, TabList } from "../components/TabList";
import { SprintView } from "../components/SprintView";
import { TeamView } from "../components/TeamView";
import { RulesView } from "../components/RulesView";
import { AgentPromptView } from "../components/AgentPromptView";
import type { Board, Card, Sprint } from "../lib/types";

// React Flow + dagre are heavy — keep them out of the entry and Agents surface initial chunk.
const OrchestraWorkView = lazy(() =>
  import("../components/OrchestraWorkView").then((m) => ({ default: m.OrchestraWorkView }))
);

type AgentsView = "team" | "orchestra" | "rules" | "agent" | "sprints";

const VIEWS: { id: AgentsView; label: string }[] = [
  { id: "team", label: "Team" },
  { id: "orchestra", label: "Orchestration" },
  { id: "rules", label: "Rules" },
  { id: "agent", label: "Agent API" },
  { id: "sprints", label: "Sprints" },
];

/**
 * One thin tab strip owns the surface's sub-views, so the rail stays global
 * and every Agents view keeps the same header rhythm.
 */
export function AgentsSurface({
  boardName,
  projectName,
  projectRoot,
  board,
  sprints,
  onSprintChanged,
  onEditCard,
}: {
  boardName: string | null;
  projectName?: string | null;
  projectRoot?: string | null;
  board: Board | null;
  sprints: Sprint[];
  onSprintChanged: () => void;
  onEditCard: (card: Card) => void;
}) {
  const location = useRouteState();
  const labelId = useId();
  const active = VIEWS.some((view) => view.id === location.tool)
    ? (location.tool as AgentsView)
    : "team";

  return (
    <div className="h-full min-h-0 flex flex-col">
      <div className="surface-tabs">
        <span id={labelId} className="surface-tabs-label">Agents</span>
        <TabList labelledBy={labelId} className="surface-tabs-list">
          {VIEWS.map((view) => (
            <Tab
              key={view.id}
              selected={active === view.id}
              onClick={() => navigate("agents", { tool: view.id })}
            >
              {view.label}
            </Tab>
          ))}
        </TabList>
      </div>
      <div className="flex-1 min-h-0 overflow-hidden">
        {active === "team" && <TeamView boardName={boardName} />}
        {active === "orchestra" && (
          <Suspense
            fallback={
              <div className="h-full flex items-center justify-center text-[12px] text-muted">
                Loading orchestration…
              </div>
            }
          >
            <OrchestraWorkView boardName={boardName} board={board} />
          </Suspense>
        )}
        {active === "rules" && <RulesView boardName={boardName} projectName={projectName} />}
        {active === "agent" && (
          <AgentPromptView
            projectName={projectName}
            boardName={boardName}
            projectRoot={projectRoot}
          />
        )}
        {active === "sprints" && (
          <SprintView
            board={board}
            sprints={sprints}
            onSprintChanged={onSprintChanged}
            onEditCard={onEditCard}
          />
        )}
      </div>
    </div>
  );
}
