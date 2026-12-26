import { FileIconKind } from "../bindings";
import { useConfigStore } from "../state/configStore";

const PAGE = "M9.5 1.5h-5a1 1 0 0 0-1 1v11a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1v-9zM9.5 1.5v3h3";
const CHEVRONS = "M5 4.5L1.5 8 5 11.5M11 4.5L14.5 8 11 11.5";
const PROMPT = "M2.5 4l4 4-4 4M8.5 12h5";
const BOX = "M2 5l6-3 6 3v6l-6 3-6-3zM2 5l6 3 6-3M8 8v6";
const FOLDER = "M1.5 12.5v-9h4.5l1.5 2h7v7z";
const FOLDER_OPEN = "M1.5 12.5v-9h4.5l1.5 2h5v2M1.5 12.5l2-5h11.5l-2 5z";

/** Each kind's outline, and its color from the theme: a language is told
 *  from another by color alone. */
const MARKS: Record<FileIconKind, [path: string, color: string]> = {
  folder: [FOLDER, "var(--accent)"],
  rust: [CHEVRONS, "var(--hue-6)"],
  javascript: [CHEVRONS, "var(--hue-2)"],
  python: [CHEVRONS, "var(--hue-0)"],
  c: [CHEVRONS, "var(--hue-5)"],
  code: [CHEVRONS, "var(--hue-4)"],
  shell: [PROMPT, "var(--hue-1)"],
  make: [PROMPT, "var(--hue-6)"],
  // A globe.
  web: ["M1.5 8a6.5 6.5 0 0 0 13 0a6.5 6.5 0 0 0-13 0zM1.5 8h13M8 1.5c-3 3-3 10 0 13M8 1.5c3 3 3 10 0 13", "var(--hue-3)"],
  // An M in a frame.
  markdown: ["M1.5 3.5h13v9h-13zM4.5 10V6L8 9l3.5-3v4", "var(--hue-0)"],
  // Braces.
  data: ["M6 2.5c-2 0-2 1-2 2.5s0 3-2 3c2 0 2 1.5 2 3s0 2.5 2 2.5M10 2.5c2 0 2 1 2 2.5s0 3 2 3c-2 0-2 1.5-2 3s0 2.5-2 2.5", "var(--hue-2)"],
  // A landscape.
  image: ["M1.5 2.5h13v11h-13zM1.5 11.5l4-4 3 3 2-2 4 4M10.5 5.5h.01", "var(--hue-4)"],
  // A padlock.
  lock: ["M3 7h10v7H3zM5 7V4.5a3 3 0 0 1 6 0V7", "var(--muted)"],
  // Two sliders.
  config: ["M1.5 5H8M12 5h2.5M8 5a2 2 0 0 0 4 0a2 2 0 0 0-4 0M1.5 11H4M8 11h6.5M4 11a2 2 0 0 0 4 0a2 2 0 0 0-4 0", "var(--subtext)"],
  archive: [BOX, "var(--hue-2)"],
  package: [BOX, "var(--hue-3)"],
  // A chip.
  binary: ["M4 4h8v8H4zM6 4V1.5M10 4V1.5M6 14.5V12M10 14.5V12M4 6H1.5M4 10H1.5M14.5 6H12M14.5 10H12", "var(--subtext)"],
  // Stacked containers.
  docker: ["M1.5 8.5h4.5v4.5H1.5zM6 8.5h4.5v4.5H6zM10.5 8.5h4v4.5h-4zM6 4h4.5v4.5H6z", "var(--hue-0)"],
  text: [`${PAGE}M6 8h4M6 11h4`, "var(--subtext)"],
  file: [PAGE, "var(--muted)"],
};

/** What a row of the file tree is, between its caret and its name; nothing
 *  with mirador.json's `fileTreeIcons` off. `open` is for a folder. */
export function FileIcon({ kind, open = false }: { kind: FileIconKind; open?: boolean }) {
  const shown = useConfigStore((s) => s.config?.fileTreeIcons ?? true);
  if (!shown) return null;
  const [path, color] = MARKS[kind];
  return (
    <svg
      className="file-icon"
      aria-hidden
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      style={{ color }}
    >
      <path d={open ? FOLDER_OPEN : path} />
    </svg>
  );
}
