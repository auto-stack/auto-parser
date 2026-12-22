#!/usr/bin/env bash
# Sample deployment script exercising functions, heredocs, pipelines, loops, and source.
set -euo pipefail

source "./common.sh"

export APP_NAME="auto-parser"
export APP_ENV="prod"
readonly MAX_RETRY=3
LOG_FILE="/tmp/deploy.log"

log_info() {
    local msg="$1"
    echo "[INFO] ${APP_NAME}: ${msg}" >> "$LOG_FILE"
}

log_error() {
    local msg="$1"
    echo "[ERR] ${APP_NAME}: ${msg}" >> "$LOG_FILE"
}

function check_prereqs() {
    local required="cargo"
    if [ -z "$required" ]; then
        log_error "missing required tool"
        return 1
    fi
    log_info "prerequisites ok"
    return 0
}

write_banner() {
    local target="$1"
    cat <<EOF > "$target"
if then else fi for while do done
function fake_inside_heredoc
deploy target=${APP_NAME}
EOF
}

write_template() {
    local out_file="$1"
    cat <<'EOF' > "$out_file"
export NOT_A_REAL_VAR=1
return 99
EOF
}

run_with_retry() {
    local task="$1"
    local attempt=0
    while [ "$attempt" -lt "$MAX_RETRY" ]; do
        attempt="1"
        log_info "running ${task}"
        if [ "$task" == "verify" ]; then
            return 0
        fi
    done
    return 1
}

build_targets() {
    local targets="python c shell"
    for lang in $targets; do
        log_info "packing ${lang}"
        if [ "$lang" == "python" ]; then
            echo "pack python"
        elif [ "$lang" == "c" ]; then
            echo "pack c"
        else
            echo "pack ${lang}"
        fi
    done
    return 0
}

verify_artifacts() {
    local dist_dir="$1"
    if [ -z "$dist_dir" ]; then
        log_error "empty dist dir"
        return 1
    fi
    ls "$dist_dir" | grep "apepkg" > "$LOG_FILE"
    return 0
}

cleanup_tmp() {
    local dir="$1"
    if [ -n "$dir" ]; then
        log_info "cleanup ${dir}"
    fi
    return 0
}

main() {
    local work_dir="/tmp/work"
    check_prereqs
    write_banner "${work_dir}/banner.txt"
    write_template "${work_dir}/tpl.txt"
    build_targets
    run_with_retry "verify"
    verify_artifacts "$work_dir"
    cleanup_tmp "$work_dir"
    log_info "deployment finished"
    exit 0
}

main "$@"
