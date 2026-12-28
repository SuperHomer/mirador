import { Harness, SkillsAnswer, StartPlace, startPlaces, teamSkillsQuestion } from "../bindings";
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
 * computer, whenever it has one to show — or mirador.json's problem in
 * their place. A start no remote can run (`start_places`' `unavailable`:
 * Codex, a role or team member a remote refuses, a start from no pane)
 * lists them dimmed with why, and only This computer starts it; a role
 * joining its tab's team gets none, and nor does a start with no
 * computer saved and nothing to say (#279). Its Path step then asks the
 * directory there, the place's own or another. A team always gets the Path step, Where or not: it is how a
 * team starts in another folder. An agent with no remote to offer starts
 * at once, here, as a shortcut means it to. `label` ("Start reviewer")
 * is the step's crumb and names a failure in the error bar. `run` starts
 * it at the place chosen (Rust resolves it: a host never comes from the
 * page), and `on` names that place when it is a remote ("on box"); a
 * failure it does not handle itself goes to the error bar. A team whose
 * start would set up skills in the project (`team_skills_question`, Rust's
 * decision) is then asked in the palette's Skills step, and `run` gets
 * the answer; otherwise it gets none.
 */
export function startHere(
  pane: string | null,
  what: StartWhat,
  label: string,
  run: (place: StartPlace, on: string | null, skills: SkillsAnswer | null) => Promise<unknown>,
) {
  const go = (place: StartPlace, on: string | null, skills: SkillsAnswer | null) =>
    void run(place, on, skills).catch((e) => reportFailure(label, e));
  const start = (place: StartPlace, on: string | null = null) => {
    const team = what.team;
    if (!team) return go(place, on, null);
    teamSkillsQuestion(team, pane, place).then(
      (question) =>
        question
          ? useUiStore.getState().askSkills({ label, question, go: (answer) => go(place, on, answer) })
          : go(place, on, null),
      (e) => reportFailure(label, e),
    );
  };
  startPlaces(pane, what.role ?? null, what.harness ?? null, what.team ?? null).then(
    (places) => {
      const remote = places.paneRemote !== null || places.computers.length > 0 || places.configProblem !== null;
      if (!remote && !what.team) return start({ kind: "local" });
      useUiStore.getState().askWhere({ label, pane, places, first: remote ? "where" : "path", go: start });
    },
    (e) => reportFailure(label, e),
  );
}
