import React, { useMemo, useState } from "react";

interface VirtualListProps {
  items: string[];
  height?: number;
  rowHeight?: number;
  emptyText?: string;
}

export const VirtualList: React.FC<VirtualListProps> = ({
  items,
  height = 240,
  rowHeight = 22,
  emptyText = "No entries yet.",
}) => {
  const [scrollTop, setScrollTop] = useState(0);

  const totalHeight = items.length * rowHeight;
  const overscan = 6;
  const startIndex = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const visibleCount = Math.ceil(height / rowHeight) + overscan * 2;
  const endIndex = Math.min(items.length, startIndex + visibleCount);

  const slice = useMemo(
    () => items.slice(startIndex, endIndex),
    [items, startIndex, endIndex]
  );

  if (items.length === 0) {
    return (
      <div className="virtual-scroll" style={{ height, padding: "12px", color: "var(--t-3)" }}>
        {emptyText}
      </div>
    );
  }

  return (
    <div
      className="virtual-scroll"
      style={{ height }}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      role="log" tabIndex={0}
      aria-label="Live log output"
    >
      <div style={{ height: totalHeight, position: "relative" }}>
        <div
          style={{
            position: "absolute",
            top: startIndex * rowHeight,
            left: 0,
            right: 0,
          }}
        >
          {slice.map((line, idx) => (
            <div
              key={startIndex + idx}
              style={{
                height: rowHeight,
                lineHeight: `${rowHeight}px`,
                padding: "0 10px",
                whiteSpace: "nowrap",
                overflow: "hidden",
                textOverflow: "ellipsis",
                color: "var(--t-2)",
              }}
            >
              {line}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};
