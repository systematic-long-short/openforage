import React, { useEffect, useMemo, useRef, useState } from "react";
import type { PaletteItem } from "../../shared/types";

interface CommandPaletteProps {
  open: boolean;
  items: PaletteItem[];
  onClose: () => void;
  onSelect: (item: PaletteItem) => void;
}

export const CommandPalette: React.FC<CommandPaletteProps> = ({
  open,
  items,
  onClose,
  onSelect,
}) => {
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setChosen(0);
      setTimeout(() => inputRef.current?.focus(), 0);
    }
  }, [open]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (it) =>
        it.label.toLowerCase().includes(q) ||
        it.group.toLowerCase().includes(q) ||
        it.hint.toLowerCase().includes(q)
    );
  }, [items, query]);

  if (!open) return null;

  return (
    <div
      className="palette-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Command Palette"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="palette-modal">
        <div style={{ padding: "12px", borderBottom: "1px solid var(--line-2)" }}>
          <input
            ref={inputRef}
            className="text-input"
            style={{ width: "100%" }}
            placeholder="Type a command, panel, or workspace…"
            aria-label="Search commands"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setChosen(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                onClose();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                setChosen((c) => Math.min(c + 1, Math.max(0, filtered.length - 1)));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setChosen((c) => Math.max(0, c - 1));
              } else if (e.key === "Enter" && filtered[chosen]) {
                e.preventDefault();
                onSelect(filtered[chosen]);
                onClose();
              }
            }}
          />
        </div>
        <div className="palette-list">
          {filtered.map((item, idx) => (
            <button
              key={`${item.group}-${item.label}`}
              type="button"
              className={`palette-item ${idx === chosen ? "selected" : ""}`}
              onClick={() => {
                onSelect(item);
                onClose();
              }}
            >
              <span>
                <span style={{ color: "var(--t-3)", marginRight: 10, fontSize: 11 }}>
                  {item.group}
                </span>
                <span style={{ color: "var(--t-1)" }}>{item.label}</span>
              </span>
              <span className="mono" style={{ color: "var(--t-3)", fontSize: 11 }}>
                {item.hint}
              </span>
            </button>
          ))}
          {filtered.length === 0 && (
            <div style={{ padding: "14px", color: "var(--t-3)" }}>
              No matching commands.
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
