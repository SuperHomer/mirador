// Every Tauri command the app registers, by name: the app's ACL manifest.
// `build.rs` includes this file — so no inner doc comments here — to have
// Tauri generate an `allow-<command>` permission for each, and to write
// the one permission set (`permissions/app-commands.toml`) the capability
// grants the host webview. With a manifest, Tauri checks the ACL for the
// app's own commands even for a local page; without one, it never did.
//
// A command missing here is refused at run time, in the app's own UI. The
// test below fails first, naming it.

pub const APP_COMMANDS: &[&str] = &[
    "workspace_snapshot",
    "get_config",
    "new_tab",
    "close_tab",
    "quit_ending_sessions",
    "claude_integration_offer",
    "setup_claude_integration",
    "dismiss_claude_integration",
    "set_active_tab",
    "rename_tab",
    "set_tab_color",
    "open_in_editor",
    "terminal_path_links",
    "terminal_message_rows",
    "open_terminal_path",
    "set_menu_actions",
    "move_tab",
    "split_pane",
    "close_pane",
    "focus_pane",
    "focus_direction",
    "paste_image",
    "send_files",
    "set_split_ratios",
    "swap_pane",
    "move_pane",
    "rotate_panes",
    "equalize_panes",
    "apply_layout",
    "set_view",
    "set_camera",
    "set_card_rect",
    "set_frame_position",
    "board_fit",
    "board_arrange",
    "board_card_camera",
    "attach_pane",
    "list_notifications",
    "mark_all_notifications_read",
    "resolve_screen_read",
    "store_scrollback",
    "load_scrollback",
    "open_browser",
    "open_diff",
    "load_diff",
    "set_diff_spec",
    "list_worktrees",
    "set_diff_worktree",
    "open_graph",
    "open_markdown",
    "open_file_tree",
    "load_file_tree",
    "file_tree_info",
    "open_tree_file_in_editor",
    "open_tree_file_diff",
    "read_markdown",
    "list_markdown",
    "watch_markdown",
    "unwatch_markdown",
    "open_agent",
    "agent_roles",
    "pick_folder",
    "open_agent_editor",
    "agent_editor_catalog",
    "agent_editor_used_by",
    "agent_editor_told",
    "agent_file_read",
    "agent_file_check",
    "agent_file_template",
    "agent_file_save",
    "agent_file_save_fields",
    "agent_file_delete",
    "agent_editor_export_team",
    "agent_editor_pick_team_bundle",
    "agent_editor_plan_team_import",
    "agent_editor_import_team",
    "open_settings",
    "settings_view",
    "set_config_value",
    "set_config_text",
    "zoom_terminals",
    "open_computers",
    "list_computers",
    "add_computer",
    "update_computer",
    "remove_computer",
    "test_computer",
    "start_team",
    "team_skills_question",
    "open_shop",
    "wake_shop",
    "shop_browse",
    "shop_add",
    "shop_team_detail",
    "shop_team_install",
    "list_teams",
    "team_cost",
    "team_add",
    "team_restart",
    "team_clear",
    "task_cards",
    "task_history",
    "task_add",
    "task_send",
    "send_next_task",
    "toggle_agent_wall",
    "set_wall_view",
    "set_wall_mode",
    "set_task_layout",
    "set_agents_per_tab",
    "get_agent_activity",
    "get_agent_trail",
    "get_trail_detail",
    "account_usage",
    "open_usage",
    "gpu_status",
    "gpu_sidebar",
    "open_gpu",
    "mark_pane_read",
    "send_queued_now",
    "zoom_pane",
    "load_graph",
    "graph_show_commit",
    "whats_new",
    "release_image",
    "open_whats_new",
    "open_ssh",
    "start_places",
    "remote_dirs",
    "ssh_hosts",
    "set_browser_bounds",
    "browser_screenshot",
    "set_browser_visible",
    "browser_navigate",
    "browser_history",
    "write_pty",
    "resize_pty",
    "ack_pty",
    "app_version",
    "available_update",
    "check_update",
    "install_update",
];

#[cfg(test)]
mod tests {
    use super::APP_COMMANDS;
    use std::collections::BTreeSet;

    /// The commands `generate_handler!` registers in lib.rs, by name.
    fn registered() -> BTreeSet<String> {
        let lib = include_str!("lib.rs");
        let start = lib.find("generate_handler![").expect("generate_handler! in lib.rs");
        let list = &lib[start + "generate_handler![".len()..];
        let list = &list[..list.find(']').expect("the end of generate_handler!")];
        list.split(',')
            .map(|path| path.trim())
            .filter(|path| !path.is_empty())
            .map(|path| path.rsplit("::").next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_manifest_lists_exactly_the_registered_commands() {
        let registered = registered();
        let listed: BTreeSet<String> = APP_COMMANDS.iter().map(|c| c.to_string()).collect();
        assert_eq!(listed.len(), APP_COMMANDS.len(), "a command listed twice in app_commands.rs");
        let missing: Vec<_> = registered.difference(&listed).collect();
        let extra: Vec<_> = listed.difference(&registered).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "src/app_commands.rs and generate_handler! in src/lib.rs disagree.\n\
             registered but not in APP_COMMANDS (the app's own UI would be refused it): {missing:?}\n\
             in APP_COMMANDS but not registered: {extra:?}"
        );
    }
}
