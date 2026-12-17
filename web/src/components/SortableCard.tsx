import React from "react";
import { useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import type { Card, Column } from "../lib/types";
import { KanbanCard } from "./KanbanCard";

interface Props {
  card: Card;
  columns: Column[];
  onMoveCard: (id: string, column: string) => void;
  onEdit: (card: Card) => void;
  onDelete: (id: string) => void;
  onTogglePin: (id: string) => void;
  onShowHistory: (cardId: string) => void;
  onShowActivity: (cardId: string) => void;
  onCopyCommitMsg: (card: Card) => void;
  onPlanCard: (card: Card) => void;
  onAskAgent: (card: Card) => void;
}

export const SortableCard = React.memo(function SortableCard({ card, columns, onMoveCard, onEdit, onDelete, onTogglePin, onShowHistory, onShowActivity, onCopyCommitMsg, onPlanCard, onAskAgent }: Props) {
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({
    id: card.id,
  });

  const style = {
    transform: CSS.Transform.toString(transform),
    transition,
    opacity: isDragging ? 0.5 : 1,
  };

  return (
    <div ref={setNodeRef} style={style}>
      <KanbanCard
        card={card}
        columns={columns}
        onMoveCard={onMoveCard}
        dragHandleRef={setActivatorNodeRef}
        dragHandleAttributes={attributes}
        dragHandleListeners={listeners}
        onEdit={onEdit}
        onDelete={onDelete}
        onTogglePin={onTogglePin}
        onShowHistory={onShowHistory}
        onShowActivity={onShowActivity}
        onCopyCommitMsg={onCopyCommitMsg}
        onPlanCard={onPlanCard}
        onAskAgent={onAskAgent}
      />
    </div>
  );
});
