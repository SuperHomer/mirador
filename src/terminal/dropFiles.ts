import { sendFiles } from "../bindings";
import { reportFailure } from "../state/uiStore";
import { getTerminal } from "./registry";

/** The element of the pane at a point of the window, in CSS pixels: its
 *  slot, or on the wall its tile's. By where the point is, not by an event's
 *  target, which a pointer held by a drag keeps to itself. */
export function paneAt(x: number, y: number): HTMLElement | null {
  return document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-pane]") ?? null;
}

/**
 * Types files' absolute paths into a pane's terminal, as a terminal does
 * with a drop: from Finder or Explorer, or from a file tree. The keyboard
 * stays where it is. Rust answers what to type: the paths themselves in a
 * local pane, the copies it sent there in an SSH pane, quoted for its shell.
 */
export function dropFiles(pane: string, paths: string[]) {
  void sendFiles(pane, paths)
    .then((text) => getTerminal(pane)?.paste(text))
    .catch((err) => reportFailure("Drop files", err));
}
