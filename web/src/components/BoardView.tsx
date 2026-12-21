import React, { useMemo, useState } from "react";
import {
  DndContext,
  DragOverlay,
  closestCenter,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
  type Announcements,
  type DragEndEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import { sortableKeyboardCoordinates } from "@dnd-kit/sortable";
import type { Board as BoardType, Card } from "../lib/types";
import { KanbanColumn } from "./KanbanColumn";
import { KanbanCard } from "./KanbanCard";

interface Props {
  board: BoardType;
  onMoveCard: (id: string, column: string) => void;
  onTogglePin: (id: string) => void;
  onAddCard: () => void;
  onAddToColumn: (colId: string) => void;
  onEditCard: (card: Card) => void;
  onDeleteCard: (id: string) => void;
  onShowHistory: (cardId: string) => void;
  onShowActivity: (cardId: string) => void;
  onCopyCommitMsg: (card: Card) => void;
  onPlanCard: (card: Card) => void;
  onAskAgent: (card: Card) => void;
}

const SCREEN_READER_INSTRUCTIONS = {
  draggable:
    "To pick up a card, press Space or Enter. While dragging, use the arrow keys to move across columns, then press Space or Enter to drop or Escape to cancel.",
};

export function BoardView({ board, onMoveCard, onTogglePin, onAddToColumn, onEditCard, onDeleteCard, onShowHistory, onShowActivity, onCopyCommitMsg, onPlanCard, onAskAgent }: Props) {
  const [activeCard, setActiveCard] = useState<Card | null>(null);

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 8 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates })
  );

  const announcements = useMemo<Announcements>(() => {
    const getCardTitle = (id: string | number) =>
      board.cards.find((c) => c.id === String(id))?.title ?? String(id);
    const getColumnName = (overId?: string | number | null) => {
      if (overId == null) return null;
      const targetId = String(overId);
      const col = board.columns.find((c) => c.id === targetId);
      if (col) return col.name;
      const overCard = board.cards.find((c) => c.id === targetId);
      if (overCard) {
        return board.columns.find((c) => c.id === overCard.column)?.name ?? overCard.column;
      }
      return null;
    };

    return {
      onDragStart({ active }) {
        return `Picked up card "${getCardTitle(active.id)}". Use arrow keys to move, Space or Enter to drop, Escape to cancel.`;
      },
      onDragOver({ active, over }) {
        const colName = getColumnName(over?.id);
        if (colName) {
          return `Card "${getCardTitle(active.id)}" is over column "${colName}".`;
        }
        return `Card "${getCardTitle(active.id)}" is no longer over a column.`;
      },
      onDragEnd({ active, over }) {
        const colName = getColumnName(over?.id);
        if (colName) {
          return `Dropped card "${getCardTitle(active.id)}" in column "${colName}".`;
        }
        return `Card "${getCardTitle(active.id)}" was dropped.`;
      },
      onDragCancel({ active }) {
        return `Dragging was cancelled. Card "${getCardTitle(active.id)}" was returned to its original position.`;
      },
    };
  }, [board]);

  function handleDragStart(event: DragStartEvent) {
    const id = String(event.active.id);
    const card = board.cards.find((c) => c.id === id);
    setActiveCard(card || null);
  }

  function handleDragEnd(event: DragEndEvent) {
    setActiveCard(null);
    const { active, over } = event;
    if (!over) return;
    const cardId = String(active.id);
    const overId = String(over.id);

    // If dropped on a column
    const targetCol = board.columns.find((c) => c.id === overId);
    if (targetCol) {
      onMoveCard(cardId, overId);
      return;
    }

    // If dropped on another card, find its column
    const card = board.cards.find((c) => c.id === overId);
    if (card) {
      onMoveCard(cardId, card.column);
    }
  }

  function handleDragCancel() {
    setActiveCard(null);
  }

  // Stable per-column arrays so React.memo'd columns/cards skip re-renders
  // when unrelated cards change.
  const cardsByColumn = useMemo(() => {
    const m: Record<string, Card[]> = {};
    for (const col of board.columns) {
      m[col.id] = board.cards
        .filter((c) => c.column === col.id)
        .sort((a, b) => (b.pinned ? 1 : 0) - (a.pinned ? 1 : 0));
    }
    return m;
  }, [board]);

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      accessibility={{
        announcements,
        screenReaderInstructions: SCREEN_READER_INSTRUCTIONS,
      }}
      onDragStart={handleDragStart}
      onDragEnd={handleDragEnd}
      onDragCancel={handleDragCancel}
    >
      <div className="flex gap-4 p-4 h-full overflow-x-auto">
        {board.columns.map((col) => (
          <KanbanColumn
            key={col.id}
            column={col}
            columns={board.columns}
            cards={cardsByColumn[col.id] || []}
            onMoveCard={onMoveCard}
            onAdd={() => onAddToColumn(col.id)}
            onEdit={onEditCard}
            onDelete={onDeleteCard}
            onTogglePin={onTogglePin}
            onShowHistory={onShowHistory}
            onShowActivity={onShowActivity}
            onCopyCommitMsg={onCopyCommitMsg}
            onPlanCard={onPlanCard}
            onAskAgent={onAskAgent}
          />
        ))}
      </div>
      <DragOverlay>
        {activeCard && (
          <div className="w-72 opacity-90">
            <KanbanCard card={activeCard} columns={board.columns} isOverlay onMoveCard={() => {}} onEdit={() => {}} onDelete={() => {}} onTogglePin={() => {}} onShowHistory={() => {}} onShowActivity={() => {}} onCopyCommitMsg={() => {}} onPlanCard={() => {}} onAskAgent={() => {}} />
          </div>
        )}
      </DragOverlay>
    </DndContext>
  );
}
