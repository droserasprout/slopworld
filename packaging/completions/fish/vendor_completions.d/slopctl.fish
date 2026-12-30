# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_slopctl_global_optspecs
    string join \n json sidecar endpoint= h/help V/version
end

function __fish_slopctl_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_slopctl_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_slopctl_using_subcommand
    set -l cmd (__fish_slopctl_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c slopctl -n "__fish_slopctl_needs_command" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_needs_command" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_needs_command" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_needs_command" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c slopctl -n "__fish_slopctl_needs_command" -s V -l version -d 'Print version'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "completions" -d 'Print a shell completion script without contacting the daemon'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "worker" -d 'Create task-owned workers from agent templates'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "agent" -d 'Create agents and control their sessions'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "project" -d 'Inspect configured projects (requires the root token or SlopWorld control)'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "board" -d 'Collaborate on project boards and archives'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "template" -d 'Discover and inspect agent templates'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "worktree" -d 'Manage project worktrees; mutations require worktree management permission'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "check" -d 'Run the project\'s checks on a worktree in a sandbox, list runs and read their logs'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "task" -d 'Manage delegated tasks; without an ID, show and updates act on your one open task'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "flow" -d 'Write, check, turn on and start flows, and follow their runs'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "decision" -d 'Ask the user questions in the Inbox and wait for answers; the user answers them'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "usage" -d 'Show account quota: each provider\'s usage windows, reset times and the reading\'s age'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "peers" -d 'List sessions visible to the caller, including host'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "status" -d 'Show caller, endpoint, daemon reachability, and pending task counts'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "doctor" -d 'Check that the daemon host can run sandboxed agents and is reached safely'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "prime" -d 'Print the agent briefing: identity, current task and cards, and the SlopWorld flow'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "sandbox" -d 'Inspect sanitized sandbox launch plans and live process trees'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "config" -d 'Read or persist daemon settings (requires the root token or SlopWorld control)'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "web" -d 'Pair browsers and manage browser sessions (the user only: requires the root token)'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "logs" -d 'Read local daemon logs, even while the daemon is down'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "endpoint" -d 'Save and list remote daemon endpoints without contacting the default daemon'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "paths" -d 'Print an absolute application path without contacting the daemon'
complete -c slopctl -n "__fish_slopctl_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand completions" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand completions" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand completions" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand completions" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -f -a "spawn" -d 'Spawn a worker and deliver TASK; its worktree remains until removed'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -f -a "queue" -d 'List spawns waiting for a worker slot, oldest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and not __fish_seen_subcommand_from spawn queue help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l card -d 'Include the card in the worker prompt and link the task and worktree' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l name -d 'Exact worker name; omitted names are generated from the project or caller' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l project -d 'Project that owns the agent' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l template -d 'Agent template name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l worktree -d 'Attach an existing worktree by ID or name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l result -d 'Declare a structured result field the worker finishes with --field; KIND is text, int, bool or a|b|c (repeatable)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l one-shot -d 'Remove the worker session on exit'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from spawn" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from queue" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from queue" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from queue" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from queue" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from help" -f -a "spawn" -d 'Spawn a worker and deliver TASK; its worktree remains until removed'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from help" -f -a "queue" -d 'List spawns waiting for a worker slot, oldest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand worker; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "start" -d 'Start an existing agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "resume" -d 'Resume an agent from its saved state'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "restart" -d 'Restart an agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "stop" -d 'Stop an agent session; one-shot workers are removed on stop'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "remove" -d 'Remove an agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "create" -d 'Create an agent, stopped unless --start is supplied'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and not __fish_seen_subcommand_from start resume restart stop remove create help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from start" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from start" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from start" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from start" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from resume" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from resume" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from resume" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from resume" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from restart" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from restart" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from restart" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from restart" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from stop" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from stop" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from stop" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from stop" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from remove" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from remove" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from remove" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -l project -d 'Project that owns the agent' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -l template -d 'Agent template name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -l start
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from create" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "start" -d 'Start an existing agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "resume" -d 'Resume an agent from its saved state'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "restart" -d 'Restart an agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "stop" -d 'Stop an agent session; one-shot workers are removed on stop'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Remove an agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "create" -d 'Create an agent, stopped unless --start is supplied'
complete -c slopctl -n "__fish_slopctl_using_subcommand agent; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -f -a "list" -d 'List configured project names'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -f -a "show" -d 'Show a project\'s full configuration'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and not __fish_seen_subcommand_from list show help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from show" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from show" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from show" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from help" -f -a "list" -d 'List configured project names'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show a project\'s full configuration'
complete -c slopctl -n "__fish_slopctl_using_subcommand project; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "list" -d 'List active and archived boards'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "show" -d 'Show a board\'s columns and cards; your project\'s board by default'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "card" -d 'Show one card: description, checklist, links, pictures and comments'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "add-card" -d 'Add a card at the end of a column, or before another card'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "add-column" -d 'Append a column, or insert it before another column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "rename-column" -d 'Rename a column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "move-column" -d 'Reorder a column; omit --before to append'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "remove-column" -d 'Remove an empty column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "column-role" -d 'Give a column a role (what land and prime act on), or clear it with none'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "set-prefix" -d 'Change the key prefix of every card on the board, keeping their numbers'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "move-card" -d 'Move a card to a column of its board, named or by role; omit --before to append'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "remove-card" -d 'Delete a card and its discussion'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "title" -d 'Rename a card'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "describe" -d 'Replace a card\'s description; give no text to clear it'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "assign" -d 'Set the sole assignee; omit the name to assign yourself'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "unassign" -d 'Clear the assignee'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "link" -d 'Attach a resource: task, worktree, card or another kind'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "unlink" -d 'Detach a resource'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "comment" -d 'Post a comment'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "edit-comment" -d 'Replace a comment\'s text, keeping its author and place'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "remove-comment" -d 'Delete a comment'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "remove-activity" -d 'Delete an activity entry'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "priority" -d 'Set the priority: low, medium, high or urgent; omit it to clear'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "label" -d 'Add labels'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "unlabel" -d 'Remove labels'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "check-add" -d 'Append a checklist item'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "check" -d 'Mark a checklist item done'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "uncheck" -d 'Mark a checklist item not done'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "check-edit" -d 'Replace a checklist item\'s text'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "check-remove" -d 'Delete a checklist item'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "attach" -d 'Attach a PNG, JPEG, GIF or WebP picture to a card'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "detach" -d 'Remove a picture from a card; IDs are in `board card`'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "archive" -d 'Archive cards, or every card of a column with --column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "restore" -d 'Put an archived card back at the end of its column, or of --column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "attachment" -d 'Save an attachment\'s picture to a file'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "delete-archive" -d 'Permanently delete an archived board and its remaining cards'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and not __fish_seen_subcommand_from list show card add-card add-column rename-column move-column remove-column column-role set-prefix move-card remove-card title describe assign unassign link unlink comment edit-comment remove-comment remove-activity priority label unlabel check-add check uncheck check-edit check-remove attach detach archive restore attachment delete-archive help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l assignee -d 'Only cards assigned to this name; "me" is the calling session' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l label -d 'Only cards with this label' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l search -d 'Only cards whose key, title, description, labels or comments contain this text' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l column -d 'Only this column, with all its cards' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l since -d 'Only cards archived on or after a date (YYYY-MM-DD) or within a span (7d, 2w)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l limit -d 'At most this many archived cards' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l all -d 'Every card of every column; without it, long columns end with a count'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l full -d 'With --json, include descriptions and checklists'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l archived -d 'List archived cards instead, most recently archived first'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from card" -l comments -d 'How many of the newest comments to print whole, or "all"; older ones are cut to a line' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from card" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from card" -l activity -d 'Include the activity log'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from card" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from card" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from card" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l before -d 'Card to insert before' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l description -d 'The description' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l description-file -d 'Read the description from a file, or from stdin with -' -r -F
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l label -d 'A label; repeat for more' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l priority -d 'The priority' -r -f -a "low\t''
medium\t''
high\t''
urgent\t''"
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l assign -d 'The assignee; "me" is the calling session' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l link -d 'A resource to attach, as KIND:TARGET (card:SW-42, task:ID); repeat for more' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-card" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-column" -l before -d 'Column to insert before' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-column" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-column" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-column" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-column" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from add-column" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from rename-column" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from rename-column" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from rename-column" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from rename-column" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from rename-column" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-column" -l before -d 'Column to insert before' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-column" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-column" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-column" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-column" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-column" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-column" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-column" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-column" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-column" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-column" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from column-role" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from column-role" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from column-role" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from column-role" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from column-role" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from set-prefix" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from set-prefix" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from set-prefix" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from set-prefix" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from set-prefix" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-card" -l role -d 'The column that holds this role instead of a named one' -r -f -a "backlog\t''
ready\t''
in_progress\t''
review\t''
blocked\t''
done\t''"
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-card" -l before -d 'Card to insert before' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-card" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-card" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-card" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from move-card" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-card" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-card" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-card" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-card" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from title" -l if-title -d 'Refuse unless the card is titled exactly this, so a wrong key changes nothing' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from title" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from title" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from title" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from title" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from describe" -l if-title -d 'Refuse unless the card is titled exactly this, so a wrong key changes nothing' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from describe" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from describe" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from describe" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from describe" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from assign" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from assign" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from assign" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from assign" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unassign" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unassign" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unassign" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unassign" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from link" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from link" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from link" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from link" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlink" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlink" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlink" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlink" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from comment" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from comment" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from comment" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from comment" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from edit-comment" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from edit-comment" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from edit-comment" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from edit-comment" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-comment" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-comment" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-comment" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-comment" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-activity" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-activity" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-activity" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from remove-activity" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from priority" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from priority" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from priority" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from priority" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from label" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from label" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from label" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from label" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlabel" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlabel" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlabel" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from unlabel" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-add" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-add" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-add" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-add" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from uncheck" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from uncheck" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from uncheck" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from uncheck" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-edit" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-edit" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-edit" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-edit" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-remove" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-remove" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-remove" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from check-remove" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attach" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attach" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attach" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attach" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from detach" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from detach" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from detach" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from detach" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -l column -d 'Archive every card of this column' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -l older-than -d 'Archive the cards last updated before a date (YYYY-MM-DD) or a span ago (7d, 2w), on the whole board or in --column. Cards with no known update time stay' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -l board -d 'Board name, key prefix or ID (default: your project\'s board)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from archive" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from restore" -l column -d 'Column name or ID' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from restore" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from restore" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from restore" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from restore" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attachment" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attachment" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attachment" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from attachment" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from delete-archive" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from delete-archive" -l confirm -d 'Required: the deletion cannot be undone'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from delete-archive" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from delete-archive" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from delete-archive" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "list" -d 'List active and archived boards'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show a board\'s columns and cards; your project\'s board by default'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "card" -d 'Show one card: description, checklist, links, pictures and comments'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "add-card" -d 'Add a card at the end of a column, or before another card'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "add-column" -d 'Append a column, or insert it before another column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "rename-column" -d 'Rename a column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "move-column" -d 'Reorder a column; omit --before to append'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "remove-column" -d 'Remove an empty column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "column-role" -d 'Give a column a role (what land and prime act on), or clear it with none'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "set-prefix" -d 'Change the key prefix of every card on the board, keeping their numbers'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "move-card" -d 'Move a card to a column of its board, named or by role; omit --before to append'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "remove-card" -d 'Delete a card and its discussion'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "title" -d 'Rename a card'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "describe" -d 'Replace a card\'s description; give no text to clear it'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "assign" -d 'Set the sole assignee; omit the name to assign yourself'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "unassign" -d 'Clear the assignee'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "link" -d 'Attach a resource: task, worktree, card or another kind'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "unlink" -d 'Detach a resource'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "comment" -d 'Post a comment'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "edit-comment" -d 'Replace a comment\'s text, keeping its author and place'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "remove-comment" -d 'Delete a comment'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "remove-activity" -d 'Delete an activity entry'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "priority" -d 'Set the priority: low, medium, high or urgent; omit it to clear'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "label" -d 'Add labels'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "unlabel" -d 'Remove labels'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "check-add" -d 'Append a checklist item'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "check" -d 'Mark a checklist item done'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "uncheck" -d 'Mark a checklist item not done'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "check-edit" -d 'Replace a checklist item\'s text'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "check-remove" -d 'Delete a checklist item'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "attach" -d 'Attach a PNG, JPEG, GIF or WebP picture to a card'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "detach" -d 'Remove a picture from a card; IDs are in `board card`'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "archive" -d 'Archive cards, or every card of a column with --column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "restore" -d 'Put an archived card back at the end of its column, or of --column'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "attachment" -d 'Save an attachment\'s picture to a file'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "delete-archive" -d 'Permanently delete an archived board and its remaining cards'
complete -c slopctl -n "__fish_slopctl_using_subcommand board; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -f -a "list" -d 'List templates enabled for the caller; root sees the full catalog'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -f -a "show" -d 'Show one accessible template'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and not __fish_seen_subcommand_from list show help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from list" -l project -d 'Project to list templates for' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from show" -l project -d 'Project to look the template up for' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from show" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from show" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from show" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from help" -f -a "list" -d 'List templates enabled for the caller; root sees the full catalog'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show one accessible template'
complete -c slopctl -n "__fish_slopctl_using_subcommand template; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -f -a "list" -d 'List registered worktrees'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -f -a "create" -d 'Allocate a worktree or register an existing checkout'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -f -a "rename" -d 'Rename a registered worktree (requires worktree management permission)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -f -a "remove" -d 'Remove worktrees by ID, name or name glob; branches and external files stay unless asked'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -f -a "land" -d 'Fast-forward the project\'s branch to a worktree, close its cards and remove it'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and not __fish_seen_subcommand_from list create rename remove land help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from list" -l project -d 'Project name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l project -d 'Project name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l name -d 'Name of the worktree and its new branch; generated when omitted' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l base -d 'Branch or commit to start from; the main checkout\'s HEAD when omitted' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l path -d 'Existing checkout to register; absolute, or starting with ~ or $VAR' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from create" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from rename" -l project -d 'Project name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from rename" -l name -d 'New name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from rename" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from rename" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from rename" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from rename" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l project -d 'Project name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l delete-files -d 'Also delete an external checkout\'s files and Git registration'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l delete-branch -d 'Also delete the branch each checkout has checked out'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l force -d 'Discard local files, worktree locks, and commits no other local branch contains'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l project -d 'Project name' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l skip-checks -d 'Land without passed checks on this tree, recording why on the cards (root only)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l dry-run -d 'Show blockers, commits and planned steps without changing anything'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l stop-sessions -d 'Stop the other sessions attached to the worktree; they stay attached, so the worktree is kept until they are moved or removed'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l keep-worktree -d 'Keep the worktree and its branch after landing'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l force-checklist -d 'Land although a linked card has unchecked checklist items (root only)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l force-review -d 'Land although the branch moved since a linked card entered review (root only)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from land" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from help" -f -a "list" -d 'List registered worktrees'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from help" -f -a "create" -d 'Allocate a worktree or register an existing checkout'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from help" -f -a "rename" -d 'Rename a registered worktree (requires worktree management permission)'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Remove worktrees by ID, name or name glob; branches and external files stay unless asked'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from help" -f -a "land" -d 'Fast-forward the project\'s branch to a worktree, close its cards and remove it'
complete -c slopctl -n "__fish_slopctl_using_subcommand worktree; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -f -a "run" -d 'Run the project\'s checks on a worktree, each in a sandbox, one at a time'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -f -a "list" -d 'List recent check runs, newest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -f -a "log" -d 'Print a run\'s output (the end of a long log)'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and not __fish_seen_subcommand_from run list log help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l project -d 'Project name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l worktree -d 'Worktree ID or name; an agent\'s own worktree by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l check -d 'Run this check even if the changes do not need it' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l wait -d 'Wait for the runs to end; fails unless every one passes'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from run" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from list" -l project -d 'Project name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from list" -l worktree -d 'Only this worktree\'s runs' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from log" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from log" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from log" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from log" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from help" -f -a "run" -d 'Run the project\'s checks on a worktree, each in a sandbox, one at a time'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from help" -f -a "list" -d 'List recent check runs, newest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from help" -f -a "log" -d 'Print a run\'s output (the end of a long log)'
complete -c slopctl -n "__fish_slopctl_using_subcommand check; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "delegate" -d 'Send TASK to AGENT'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "list" -d 'List newest tasks first; terminal tasks are hidden unless --all or --status is used'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "show" -d 'Show one task by its exact ID; without one, your one open task'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "wait" -d 'Wait until the task ends or stalls; print status changes to stderr'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "accept" -d 'Accept a queued task, with an optional note'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "progress" -d 'Set an accepted task to working, with an optional note'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "finish" -d 'Mark a task done, with an optional result. When the project\'s finish gate is on, the checks run first and a failure comes back as your next input'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "fail" -d 'Mark a task failed, with an optional reason'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "followup" -d 'Send a follow-up prompt to the current worker run (requires follow-up permission); the words are the required message'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "cancel" -d 'Cancel a task without stopping its worker; ID is required'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "remove" -d 'Remove one terminal task you sent; ID is required. The root token or SlopWorld control also removes others\' and unfinished tasks'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "prune" -d 'Remove terminal tasks the caller sent; received and unfinished tasks always stay'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and not __fish_seen_subcommand_from delegate list show wait accept progress finish fail followup cancel remove prune help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from delegate" -l card -d 'Link the new task to this card' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from delegate" -l result -d 'Declare a structured result field the recipient finishes with --field; KIND is text, int, bool or a|b|c (repeatable)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from delegate" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from delegate" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from delegate" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from delegate" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l status -d 'Only tasks with this status' -r -f -a "queued\t''
accepted\t''
working\t''
done\t''
failed\t''
canceled\t''"
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l all -d 'Also finished tasks'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l sent -d 'Only tasks you sent'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l received -d 'Only tasks you received'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from show" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from show" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from show" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from wait" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from wait" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from wait" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from wait" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from accept" -l id -d 'Task ID (default: your one open task, else SLOPWORLD_TASK_ID; follow-ups: SLOPWORLD_TASK_ID)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from accept" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from accept" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from accept" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from accept" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from progress" -l id -d 'Task ID (default: your one open task, else SLOPWORLD_TASK_ID; follow-ups: SLOPWORLD_TASK_ID)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from progress" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from progress" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from progress" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from progress" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -l skip-checks -d 'Skip the project\'s finish gate, saying why; the sender sees the reason. Put it before the result text' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -l field -d 'A structured result value the task declared (repeatable); put it before the result text' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -l id -d 'Task ID (default: your one open task, else SLOPWORLD_TASK_ID; follow-ups: SLOPWORLD_TASK_ID)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from finish" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from fail" -l id -d 'Task ID (default: your one open task, else SLOPWORLD_TASK_ID; follow-ups: SLOPWORLD_TASK_ID)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from fail" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from fail" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from fail" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from fail" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from followup" -l id -d 'Task ID (default: your one open task, else SLOPWORLD_TASK_ID; follow-ups: SLOPWORLD_TASK_ID)' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from followup" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from followup" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from followup" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from followup" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from cancel" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from cancel" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from cancel" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from cancel" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from remove" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from remove" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from remove" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from prune" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from prune" -l all-participants -d 'Also remove every other participant\'s terminal tasks (requires the root token or SlopWorld control)'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from prune" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from prune" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from prune" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "delegate" -d 'Send TASK to AGENT'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "list" -d 'List newest tasks first; terminal tasks are hidden unless --all or --status is used'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show one task by its exact ID; without one, your one open task'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "wait" -d 'Wait until the task ends or stalls; print status changes to stderr'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "accept" -d 'Accept a queued task, with an optional note'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "progress" -d 'Set an accepted task to working, with an optional note'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "finish" -d 'Mark a task done, with an optional result. When the project\'s finish gate is on, the checks run first and a failure comes back as your next input'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "fail" -d 'Mark a task failed, with an optional reason'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "followup" -d 'Send a follow-up prompt to the current worker run (requires follow-up permission); the words are the required message'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "cancel" -d 'Cancel a task without stopping its worker; ID is required'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Remove one terminal task you sent; ID is required. The root token or SlopWorld control also removes others\' and unfinished tasks'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "prune" -d 'Remove terminal tasks the caller sent; received and unfinished tasks always stay'
complete -c slopctl -n "__fish_slopctl_using_subcommand task; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "list" -d 'List flows: mode, approval, validity and live runs'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "show" -d 'Show a flow: summary, triggers, inputs, mode, approval and diagnostics'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "apply" -d 'Save a local NAME.star, and NAME_test.star beside it, as the project\'s flow NAME'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "templates" -d 'List the built-in flow templates (Deliver first)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "new" -d 'Create the project\'s flow NAME as a copy of a built-in template, with its tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "check" -d 'Check a local NAME.star and its tests without saving; exits 1 on errors or failed tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "test" -d 'Run a saved flow\'s tests; exits 1 on errors or failed tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "dry-run" -d 'Run a saved flow against a recorded event or given inputs, with no side effects'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "enable" -d 'Turn a flow on; it must be valid and not await approval'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "disable" -d 'Turn a flow off; live runs continue'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "approve" -d 'Approve the version of a flow you reviewed, named by its review hash (the user only: requires the root token)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "start" -d 'Start a flow; its inputs are flags after NAME'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "runs" -d 'List runs, newest first; with NAME, only that flow\'s'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "run" -d 'Inspect and steer one run'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and not __fish_seen_subcommand_from list show apply templates new check test dry-run enable disable approve start runs run help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from list" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from show" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from show" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from show" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from show" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from apply" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from apply" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from apply" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from apply" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from apply" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from templates" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from templates" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from templates" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from templates" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from new" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from new" -l template -d 'The template\'s name, from `flow templates`' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from new" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from new" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from new" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from new" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from check" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from check" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from check" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from check" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from check" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from test" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from test" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from test" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from test" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from test" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from dry-run" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from dry-run" -l event -d 'Replay this recorded event as the trigger: board:SEQ or workspace:SEQ' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from dry-run" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from dry-run" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from dry-run" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from dry-run" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from enable" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from enable" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from enable" -l dry-run -d 'Handle real events but only record what the flow would do'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from enable" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from enable" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from enable" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from disable" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from disable" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from disable" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from disable" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from disable" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from approve" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from approve" -l hash -d 'The review hash of the reviewed version (its source and every file it loads), from `flow show`' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from approve" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from approve" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from approve" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from approve" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from start" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from start" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from start" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from start" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from start" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from runs" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from runs" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from runs" -l live -d 'Only runs that have not ended (running, waiting, needing you, uncertain)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from runs" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from runs" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from runs" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -f -a "show" -d 'Show a run: its timeline of calls, current wait and deadline, log and what it created'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -f -a "cancel" -d 'Cancel a run; agents, worktrees and tasks it created stay'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -f -a "retry" -d 'Re-execute an uncertain run\'s last call'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -f -a "skip" -d 'Record an uncertain run\'s last call as skipped and go on'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -f -a "reassign" -d 'Send the run\'s fix tasks to AGENT from now on'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from run" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "list" -d 'List flows: mode, approval, validity and live runs'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show a flow: summary, triggers, inputs, mode, approval and diagnostics'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "apply" -d 'Save a local NAME.star, and NAME_test.star beside it, as the project\'s flow NAME'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "templates" -d 'List the built-in flow templates (Deliver first)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "new" -d 'Create the project\'s flow NAME as a copy of a built-in template, with its tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "check" -d 'Check a local NAME.star and its tests without saving; exits 1 on errors or failed tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "test" -d 'Run a saved flow\'s tests; exits 1 on errors or failed tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "dry-run" -d 'Run a saved flow against a recorded event or given inputs, with no side effects'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "enable" -d 'Turn a flow on; it must be valid and not await approval'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "disable" -d 'Turn a flow off; live runs continue'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "approve" -d 'Approve the version of a flow you reviewed, named by its review hash (the user only: requires the root token)'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "start" -d 'Start a flow; its inputs are flags after NAME'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "runs" -d 'List runs, newest first; with NAME, only that flow\'s'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "run" -d 'Inspect and steer one run'
complete -c slopctl -n "__fish_slopctl_using_subcommand flow; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "list" -d 'List open decisions you can see, newest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "show" -d 'Show a decision: question, choices, links, deadline and answer'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "answer" -d 'Answer a decision (the user only: requires the root token); the first answer wins'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "ask" -d 'Ask the user a question in the Inbox and print its ID'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "wait" -d 'Wait until a decision is answered and print the answer'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "withdraw" -d 'Withdraw a question you asked'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and not __fish_seen_subcommand_from list show answer ask wait withdraw help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from list" -l all -d 'Also list answered, withdrawn and expired ones'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from show" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from show" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from show" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l comment -d 'The answer\'s comment' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l check -d 'Tick an item; repeatable' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l uncheck -d 'Clear an item; repeatable' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l item-text -d 'Write a line of text on an item; repeatable' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from answer" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l choice -d 'A choice the user can pick; repeatable' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l item -d 'A row with a checkbox and a text field, answered with the choice; repeatable' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l title -d 'Short title for the Inbox' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l about -d 'What the question is about: worktree:ID, card:KEY or task:ID; repeatable' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l comment -d 'Whether the answer takes a comment' -r -f -a "optional\t''
required\t''"
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l deadline -d 'Time the user has to answer before the default applies, such as 24h' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l default -d 'The choice that answers the decision when the deadline passes' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l project -d 'Project ID or name; an agent\'s own project by default' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from ask" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from wait" -l timeout -d 'Give up after this long, such as 30min or 2h' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from wait" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from wait" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from wait" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from wait" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from withdraw" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from withdraw" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from withdraw" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from withdraw" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "list" -d 'List open decisions you can see, newest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show a decision: question, choices, links, deadline and answer'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "answer" -d 'Answer a decision (the user only: requires the root token); the first answer wins'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "ask" -d 'Ask the user a question in the Inbox and print its ID'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "wait" -d 'Wait until a decision is answered and print the answer'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "withdraw" -d 'Withdraw a question you asked'
complete -c slopctl -n "__fish_slopctl_using_subcommand decision; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand usage" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand usage" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand usage" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand usage" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand peers" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand peers" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand peers" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand peers" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand status" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand status" -l check -d 'Only ask whether the daemon answers, giving up after a few seconds (for health checks)'
complete -c slopctl -n "__fish_slopctl_using_subcommand status" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand status" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand status" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand doctor" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand doctor" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand doctor" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand doctor" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand prime" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand prime" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand prime" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand prime" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and not __fish_seen_subcommand_from inspect help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and not __fish_seen_subcommand_from inspect help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and not __fish_seen_subcommand_from inspect help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and not __fish_seen_subcommand_from inspect help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and not __fish_seen_subcommand_from inspect help" -f -a "inspect" -d 'Show the saved sanitized plan and live process tree, when available'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and not __fish_seen_subcommand_from inspect help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and __fish_seen_subcommand_from inspect" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and __fish_seen_subcommand_from inspect" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and __fish_seen_subcommand_from inspect" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and __fish_seen_subcommand_from inspect" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and __fish_seen_subcommand_from help" -f -a "inspect" -d 'Show the saved sanitized plan and live process tree, when available'
complete -c slopctl -n "__fish_slopctl_using_subcommand sandbox; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -f -a "get" -d 'Read one setting'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -f -a "set" -d 'Persist one setting; pass - for daemon.token to enter it without echo or from stdin'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and not __fish_seen_subcommand_from get set help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from get" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from get" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from get" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from get" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from set" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from set" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from set" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "get" -d 'Read one setting'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "set" -d 'Persist one setting; pass - for daemon.token to enter it without echo or from stdin'
complete -c slopctl -n "__fish_slopctl_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -f -a "pair" -d 'Generate a five-minute, one-time pairing code and URL'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -f -a "list" -d 'List live browser sessions'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -f -a "revoke" -d 'Revoke a live session and disconnect its sockets'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and not __fish_seen_subcommand_from pair list revoke help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from pair" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from pair" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from pair" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from pair" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from revoke" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from revoke" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from revoke" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from revoke" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from help" -f -a "pair" -d 'Generate a five-minute, one-time pairing code and URL'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from help" -f -a "list" -d 'List live browser sessions'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from help" -f -a "revoke" -d 'Revoke a live session and disconnect its sockets'
complete -c slopctl -n "__fish_slopctl_using_subcommand web; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand logs" -s n -l lines -d 'Maximum recent lines' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand logs" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand logs" -s f -l follow -d 'Keep reading appended lines'
complete -c slopctl -n "__fish_slopctl_using_subcommand logs" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand logs" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand logs" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -f -a "add" -d 'Verify a remote daemon and save it as endpoints/NAME.toml; prompt for its key if needed'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -f -a "list" -d 'List saved endpoint names and URLs'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and not __fish_seen_subcommand_from add list help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from add" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from add" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from add" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from add" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from list" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from list" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from list" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from help" -f -a "add" -d 'Verify a remote daemon and save it as endpoints/NAME.toml; prompt for its key if needed'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from help" -f -a "list" -d 'List saved endpoint names and URLs'
complete -c slopctl -n "__fish_slopctl_using_subcommand endpoint; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand paths" -l endpoint -d 'Select endpoints/NAME.toml' -r
complete -c slopctl -n "__fish_slopctl_using_subcommand paths" -l json -d 'Print JSON instead of human-readable output'
complete -c slopctl -n "__fish_slopctl_using_subcommand paths" -l sidecar -d 'Select the sidecar endpoint and log sources'
complete -c slopctl -n "__fish_slopctl_using_subcommand paths" -s h -l help -d 'Print help'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "completions" -d 'Print a shell completion script without contacting the daemon'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "worker" -d 'Create task-owned workers from agent templates'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "agent" -d 'Create agents and control their sessions'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "project" -d 'Inspect configured projects (requires the root token or SlopWorld control)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "board" -d 'Collaborate on project boards and archives'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "template" -d 'Discover and inspect agent templates'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "worktree" -d 'Manage project worktrees; mutations require worktree management permission'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "check" -d 'Run the project\'s checks on a worktree in a sandbox, list runs and read their logs'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "task" -d 'Manage delegated tasks; without an ID, show and updates act on your one open task'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "flow" -d 'Write, check, turn on and start flows, and follow their runs'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "decision" -d 'Ask the user questions in the Inbox and wait for answers; the user answers them'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "usage" -d 'Show account quota: each provider\'s usage windows, reset times and the reading\'s age'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "peers" -d 'List sessions visible to the caller, including host'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "status" -d 'Show caller, endpoint, daemon reachability, and pending task counts'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "doctor" -d 'Check that the daemon host can run sandboxed agents and is reached safely'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "prime" -d 'Print the agent briefing: identity, current task and cards, and the SlopWorld flow'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "sandbox" -d 'Inspect sanitized sandbox launch plans and live process trees'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "config" -d 'Read or persist daemon settings (requires the root token or SlopWorld control)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "web" -d 'Pair browsers and manage browser sessions (the user only: requires the root token)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "logs" -d 'Read local daemon logs, even while the daemon is down'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "endpoint" -d 'Save and list remote daemon endpoints without contacting the default daemon'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "paths" -d 'Print an absolute application path without contacting the daemon'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and not __fish_seen_subcommand_from completions worker agent project board template worktree check task flow decision usage peers status doctor prime sandbox config web logs endpoint paths help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worker" -f -a "spawn" -d 'Spawn a worker and deliver TASK; its worktree remains until removed'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worker" -f -a "queue" -d 'List spawns waiting for a worker slot, oldest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from agent" -f -a "start" -d 'Start an existing agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from agent" -f -a "resume" -d 'Resume an agent from its saved state'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from agent" -f -a "restart" -d 'Restart an agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from agent" -f -a "stop" -d 'Stop an agent session; one-shot workers are removed on stop'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from agent" -f -a "remove" -d 'Remove an agent session'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from agent" -f -a "create" -d 'Create an agent, stopped unless --start is supplied'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from project" -f -a "list" -d 'List configured project names'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from project" -f -a "show" -d 'Show a project\'s full configuration'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "list" -d 'List active and archived boards'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "show" -d 'Show a board\'s columns and cards; your project\'s board by default'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "card" -d 'Show one card: description, checklist, links, pictures and comments'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "add-card" -d 'Add a card at the end of a column, or before another card'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "add-column" -d 'Append a column, or insert it before another column'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "rename-column" -d 'Rename a column'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "move-column" -d 'Reorder a column; omit --before to append'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "remove-column" -d 'Remove an empty column'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "column-role" -d 'Give a column a role (what land and prime act on), or clear it with none'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "set-prefix" -d 'Change the key prefix of every card on the board, keeping their numbers'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "move-card" -d 'Move a card to a column of its board, named or by role; omit --before to append'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "remove-card" -d 'Delete a card and its discussion'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "title" -d 'Rename a card'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "describe" -d 'Replace a card\'s description; give no text to clear it'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "assign" -d 'Set the sole assignee; omit the name to assign yourself'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "unassign" -d 'Clear the assignee'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "link" -d 'Attach a resource: task, worktree, card or another kind'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "unlink" -d 'Detach a resource'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "comment" -d 'Post a comment'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "edit-comment" -d 'Replace a comment\'s text, keeping its author and place'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "remove-comment" -d 'Delete a comment'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "remove-activity" -d 'Delete an activity entry'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "priority" -d 'Set the priority: low, medium, high or urgent; omit it to clear'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "label" -d 'Add labels'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "unlabel" -d 'Remove labels'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "check-add" -d 'Append a checklist item'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "check" -d 'Mark a checklist item done'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "uncheck" -d 'Mark a checklist item not done'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "check-edit" -d 'Replace a checklist item\'s text'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "check-remove" -d 'Delete a checklist item'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "attach" -d 'Attach a PNG, JPEG, GIF or WebP picture to a card'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "detach" -d 'Remove a picture from a card; IDs are in `board card`'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "archive" -d 'Archive cards, or every card of a column with --column'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "restore" -d 'Put an archived card back at the end of its column, or of --column'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "attachment" -d 'Save an attachment\'s picture to a file'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from board" -f -a "delete-archive" -d 'Permanently delete an archived board and its remaining cards'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from template" -f -a "list" -d 'List templates enabled for the caller; root sees the full catalog'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from template" -f -a "show" -d 'Show one accessible template'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worktree" -f -a "list" -d 'List registered worktrees'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worktree" -f -a "create" -d 'Allocate a worktree or register an existing checkout'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worktree" -f -a "rename" -d 'Rename a registered worktree (requires worktree management permission)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worktree" -f -a "remove" -d 'Remove worktrees by ID, name or name glob; branches and external files stay unless asked'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from worktree" -f -a "land" -d 'Fast-forward the project\'s branch to a worktree, close its cards and remove it'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from check" -f -a "run" -d 'Run the project\'s checks on a worktree, each in a sandbox, one at a time'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from check" -f -a "list" -d 'List recent check runs, newest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from check" -f -a "log" -d 'Print a run\'s output (the end of a long log)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "delegate" -d 'Send TASK to AGENT'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "list" -d 'List newest tasks first; terminal tasks are hidden unless --all or --status is used'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "show" -d 'Show one task by its exact ID; without one, your one open task'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "wait" -d 'Wait until the task ends or stalls; print status changes to stderr'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "accept" -d 'Accept a queued task, with an optional note'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "progress" -d 'Set an accepted task to working, with an optional note'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "finish" -d 'Mark a task done, with an optional result. When the project\'s finish gate is on, the checks run first and a failure comes back as your next input'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "fail" -d 'Mark a task failed, with an optional reason'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "followup" -d 'Send a follow-up prompt to the current worker run (requires follow-up permission); the words are the required message'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "cancel" -d 'Cancel a task without stopping its worker; ID is required'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "remove" -d 'Remove one terminal task you sent; ID is required. The root token or SlopWorld control also removes others\' and unfinished tasks'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from task" -f -a "prune" -d 'Remove terminal tasks the caller sent; received and unfinished tasks always stay'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "list" -d 'List flows: mode, approval, validity and live runs'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "show" -d 'Show a flow: summary, triggers, inputs, mode, approval and diagnostics'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "apply" -d 'Save a local NAME.star, and NAME_test.star beside it, as the project\'s flow NAME'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "templates" -d 'List the built-in flow templates (Deliver first)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "new" -d 'Create the project\'s flow NAME as a copy of a built-in template, with its tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "check" -d 'Check a local NAME.star and its tests without saving; exits 1 on errors or failed tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "test" -d 'Run a saved flow\'s tests; exits 1 on errors or failed tests'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "dry-run" -d 'Run a saved flow against a recorded event or given inputs, with no side effects'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "enable" -d 'Turn a flow on; it must be valid and not await approval'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "disable" -d 'Turn a flow off; live runs continue'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "approve" -d 'Approve the version of a flow you reviewed, named by its review hash (the user only: requires the root token)'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "start" -d 'Start a flow; its inputs are flags after NAME'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "runs" -d 'List runs, newest first; with NAME, only that flow\'s'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from flow" -f -a "run" -d 'Inspect and steer one run'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from decision" -f -a "list" -d 'List open decisions you can see, newest first'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from decision" -f -a "show" -d 'Show a decision: question, choices, links, deadline and answer'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from decision" -f -a "answer" -d 'Answer a decision (the user only: requires the root token); the first answer wins'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from decision" -f -a "ask" -d 'Ask the user a question in the Inbox and print its ID'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from decision" -f -a "wait" -d 'Wait until a decision is answered and print the answer'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from decision" -f -a "withdraw" -d 'Withdraw a question you asked'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from sandbox" -f -a "inspect" -d 'Show the saved sanitized plan and live process tree, when available'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "get" -d 'Read one setting'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "set" -d 'Persist one setting; pass - for daemon.token to enter it without echo or from stdin'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from web" -f -a "pair" -d 'Generate a five-minute, one-time pairing code and URL'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from web" -f -a "list" -d 'List live browser sessions'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from web" -f -a "revoke" -d 'Revoke a live session and disconnect its sockets'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from endpoint" -f -a "add" -d 'Verify a remote daemon and save it as endpoints/NAME.toml; prompt for its key if needed'
complete -c slopctl -n "__fish_slopctl_using_subcommand help; and __fish_seen_subcommand_from endpoint" -f -a "list" -d 'List saved endpoint names and URLs'
