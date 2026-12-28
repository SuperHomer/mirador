import { useId } from "react";
import { FlowLayout } from "../bindings";

/** Sizes, in pixels: Rust lays the diagram out in columns and rows, and
 *  only this turns them into positions. */
const GUTTER = 120; // the phase labels, left of the first lifeline
const COLUMN = 150;
const ROW = 34;
const HEADER = 44;
const SUBAGENT = 14;
const LOOP = 22; // how far a self-edge reaches right of its lifeline
// Text is clipped by count, not measured: about this many pixels a character.
const CHAR = 6.5;
// A self-edge's label, beside its loop.
const LOOP_LABEL = COLUMN / 2 + 20;

/** `text` cut to `width` pixels of characters, with an ellipsis. */
function fit(text: string, width: number): string {
  const max = Math.max(3, Math.floor(width / CHAR));
  return text.length <= max ? text : `${text.slice(0, max - 1)}…`;
}

/**
 * A shop team's flow as a sequence diagram, from the layout Rust made
 * (`shop_team::flow_layout`): a lifeline a column, an arrow a row, a
 * band a phase. Every label is a text node React escapes, never markup
 * from the shop; one cut short has its whole text as a tooltip.
 */
export function FlowDiagram({ layout }: { layout: FlowLayout }) {
  const arrow = `flow-arrow-${useId().replace(/:/g, "")}`;
  const subagents = Math.max(0, ...layout.columns.map((c) => c.subagents.length));
  const top = HEADER + subagents * SUBAGENT + 10;
  // A loop on the last lifeline reaches past its column: room for it and
  // its label.
  const last = layout.columns.length - 1;
  const overhang = layout.rows.some((r) => r.from === r.to && r.from === last) ? LOOP + 4 + LOOP_LABEL - COLUMN / 2 : 0;
  const width = GUTTER + layout.columns.length * COLUMN + Math.max(0, overhang);
  const height = top + layout.rows.length * ROW + 10;
  const x = (column: number) => GUTTER + column * COLUMN + COLUMN / 2;
  const y = (row: number) => top + row * ROW + ROW / 2;
  if (layout.columns.length === 0) return null;
  return (
    <div className="flow-diagram">
      <svg width={width} height={height} role="img" aria-label="How the team works">
        <defs>
          <marker id={arrow} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
            <path d="M 0 0 L 10 5 L 0 10 z" className="flow-arrowhead" />
          </marker>
        </defs>
        {layout.phases.map((p, i) => {
          const y0 = top + p.first * ROW;
          const h = (p.last - p.first + 1) * ROW;
          const repeats = p.loop ? `repeats ${p.loop}` : null;
          // One row has room for one line: the loop goes beside the name.
          const oneLine = p.first === p.last;
          const head = oneLine && repeats ? `${p.name} ↻ ${repeats}` : p.name;
          return (
            <g key={`${p.name} ${p.first}`}>
              <rect x={0} y={y0} width={width} height={h} className={`flow-band${i % 2 ? " odd" : ""}`} />
              <text x={8} y={y0 + (oneLine ? ROW / 2 + 4 : 15)} className="flow-phase">
                <title>{head}</title>
                {fit(head, GUTTER - 12)}
              </text>
              {repeats && !oneLine && (
                <text x={8} y={y0 + 29} className="flow-loop">
                  <title>{repeats}</title>
                  {fit(`↻ ${repeats}`, GUTTER - 12)}
                </text>
              )}
            </g>
          );
        })}
        {layout.columns.map((c) => {
          const cx = x(c.index);
          const name = c.lead ? `${c.label} · lead` : c.label;
          return (
            <g key={c.index}>
              <line x1={cx} y1={HEADER - 6} x2={cx} y2={height - 4} className="flow-lifeline" />
              <text x={cx} y={16} textAnchor="middle" className={`flow-column${c.lead ? " lead" : ""}`}>
                <title>{name}</title>
                {fit(name, COLUMN - 10)}
              </text>
              {c.sublabel && (
                <text x={cx} y={31} textAnchor="middle" className="flow-sublabel">
                  <title>{c.sublabel}</title>
                  {fit(c.sublabel, COLUMN - 10)}
                </text>
              )}
              {c.subagents.map((s, i) => (
                <text key={`${i} ${s}`} x={cx} y={HEADER + 8 + i * SUBAGENT} textAnchor="middle" className="flow-subagent">
                  <title>{`spawns ${s}`}</title>
                  {fit(`+ ${s}`, COLUMN - 10)}
                </text>
              ))}
            </g>
          );
        })}
        {layout.rows.map((r) => {
          const ry = y(r.index);
          const x1 = x(r.from);
          const x2 = x(r.to);
          if (r.from === r.to) {
            return (
              <g key={r.index}>
                <path
                  d={`M ${x1} ${ry - 7} h ${LOOP} v 14 h ${-LOOP + 2}`}
                  className="flow-edge"
                  markerEnd={`url(#${arrow})`}
                />
                <text x={x1 + LOOP + 4} y={ry + 4} className="flow-label">
                  <title>{r.label}</title>
                  {fit(r.label, LOOP_LABEL)}
                </text>
              </g>
            );
          }
          const span = Math.abs(x2 - x1);
          return (
            <g key={r.index}>
              <line x1={x1} y1={ry} x2={x2 + (x2 > x1 ? -3 : 3)} y2={ry} className="flow-edge" markerEnd={`url(#${arrow})`} />
              <text x={(x1 + x2) / 2} y={ry - 5} textAnchor="middle" className="flow-label">
                <title>{r.label}</title>
                {fit(r.label, span - 12)}
              </text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}
