import { Harness, StartPlace, startPlaces } from "../bindings";
import { reportFailure, useUiStore } from "../state/uiStore";

/** What is started: a role, a plain harness, or a team. */
export interface StartWhat {
  role?: string | null;
  harness?: Harness | null;
  team?: string | null;
}

/**
 * Starts an agent or a team from `pane`, as the person asked. The
 * palette's Where step asks here, on the pane's remote or on a saved
 * computer, when there is any remote to offer and one can run it
 * (`start_places` says: not for Codex, a role or team member a remote
 * refuses, a start from no pane — `unavailable` — nor a role joining its
 * tab's team); its Path step then asks the directory there, the place's own or
 * another. A team always gets the Path step, Where or not: it is how a
 * team starts in another folder. An agent with no remote to offer starts
 * at once, here, as a shortcut means it to. `label` ("Start reviewer")
 * is the step's crumb and names a failure in the error bar. `run` starts
 * it at the place chosen (Rust resolves it: a host never comes from the
 * page), and `on` names that place when it is a remote ("on box"); a
 * failure it does not handle itself goes to the error bar.
 */
export function startHere(
  pane: string | null,
  what: StartWhat,
  label: string,
  run: (place: StartPlace, on: string | null) => Promise<unknown>,
) {
  const start = (place: StartPlace, on: string | null = null) =>
    void run(place, on).catch((e) => reportFailure(label, e));
  startPlaces(pane, what.role ?? null, what.harness ?? null, what.team ?? null).then(
    (places) => {
      const remote = places.unavailable === null && (places.paneRemote !== null || places.computers.length > 0);
      if (!remote && !what.team) return start({ kind: "local" });
      useUiStore.getState().askWhere({ label, pane, places, first: remote ? "where" : "path", go: start });
    },
    (e) => reportFailure(label, e),
  );
}
