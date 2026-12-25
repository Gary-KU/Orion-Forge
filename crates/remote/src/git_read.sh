# Fixed command, not a file on the server. One request from the Rust Git
# reader, one system Git invocation, one bounded frame. No PTY or startup rc.
set -uo pipefail
exec 2>/dev/null
# Older desktops can keep /bin separate from /usr/bin. Resolve fixed tools
# from those two root-owned directories only; never consult PATH.
tool() {
    if [[ -x /usr/bin/$1 ]]; then TOOL=/usr/bin/$1
    elif [[ -x /bin/$1 ]]; then TOOL=/bin/$1
    else return 1
    fi
}
tool git && GIT=$TOOL || GIT=
tool grep && GREP=$TOOL || GREP=
tool readlink && READLINK=$TOOL || READLINK=
tool stat && STAT=$TOOL || STAT=
tool uname && UNAME=$TOOL || UNAME=
tool perl && PERL=$TOOL || PERL=
tool env && ENV=$TOOL || ENV=
tool timeout && TIMEOUT=$TOOL || TIMEOUT=
tool head && HEAD=$TOOL || HEAD=
tool base64 && BASE64=$TOOL || BASE64=
reply() { printf 'Content-Length: %d\r\n\r\n%s' "${#1}" "$1"; exit 0; }
fail() { reply "error $1"; }
IFS= read -r header && IFS= read -r blank || exit 1
[[ $header =~ ^Content-Length:\ ([1-9][0-9]{0,4})$'\r'$ && $blank == $'\r' ]] || fail bad
size=${BASH_REMATCH[1]}
(( size <= 16384 )) && IFS= read -r -N "$size" body || fail bad
# Exact, literal fields only. Never source, expand, or evaluate stdin.
field() { [[ $body == *$'\n'* ]] || fail bad; value=${body%%$'\n'*}; body=${body#*$'\n'}; }
field; login=$value
field; root=$value
field; cwd=$value
field; expected=$value
field; grant=$value
field; literal=$value
field; op=$value
args=()
while [[ -n $body ]]; do field; args+=("$value"); done
[[ $UID != 0 && $UID == "$EUID" && $login == "$HOME" && $(pwd -P) == "$login" && $root == /* && $root != / && $login != "$root" && $login != "$root/"* ]] || fail login

# Inspect existing ancestors in order. In particular -e must not run on a
# symlink: even a stat of the external store needs the exact separate grant.
directory() {
    local tail=${1#/} path= part
    while [[ -n $tail ]]; do
        part=${tail%%/*}; path+=/$part
        [[ -n $part && $part != . && $part != .. && ! -L $path && -d $path && -x $path ]] || fail unsafe
        [[ $tail == */* ]] || break
        tail=${tail#*/}
    done
}
# Discover the nearest repository root at or above the authorized project
# root. This only tests for a .git marker; it never reads repository files or
# resolves a symlink target. The desktop must obtain fresh consent before
# using a root above the current project grant.
if [[ $op == discover ]]; then
    [[ -z $grant && -z $literal ]] || fail bad
    path=$root
    for ((i = 0; i < 64; i++)); do
        directory "$path"
        [[ -L $path/.git || -e $path/.git ]] && reply "discover"$'\n'"$path"$'\n'
        [[ $path != / ]] || break
        path=${path%/*}
        [[ -n $path ]] || path=/
    done
    reply "none"$'\n'
fi
nearest() {
    repo=$cwd; tree=$root${repo:+/$repo}
    directory "$tree"
    while :; do
        marker=$tree/.git
        [[ -L $marker || -e $marker ]] && break
        [[ -n $repo ]] || fail missing
        if [[ $repo == */* ]]; then repo=${repo%/*}; else repo=; fi
        tree=$root${repo:+/$repo}
    done
    [[ $expected == / || $expected == "$repo" ]] || fail changed
    raw=
    if [[ -L $marker ]]; then
        [[ -n $READLINK ]] || fail unsafe
        IFS= read -r -d '' raw < <("$READLINK" -z -- "$marker") || fail unsafe
        [[ -n $raw && $raw != *[[:cntrl:]]* ]] || fail unsafe
    fi
}
nearest
if [[ $op == link ]]; then
    [[ -n $raw && -z $grant ]] || fail unsafe
    reply "link"$'\n'"$repo"$'\n'"$raw"
fi
[[ -n $GIT && -x $GIT ]] || fail git

pointer() {
    [[ ! -L $1 && -f $1 && -r $1 ]] || fail unsafe
    if IFS= read -r -d '' -n 4097 value < "$1"; then fail unsafe; fi
    value=${value%$'\n'}; value=${value%$'\r'}
    [[ -n $value && $value != *[[:cntrl:]]* ]] || fail unsafe
}
# Resolve under the approved floor lexically BEFORE any access. Never use
# realpath to discover an unapproved destination or collapse a link/.. pair.
resolve() {
    local rest=$2 part descending=0
    dest=$1
    if [[ $rest == /* ]]; then
        [[ $rest == "$root/"* ]] || fail outside
        dest=$root; rest=${rest#"$root/"}
    fi
    while [[ -n $rest ]]; do
        part=${rest%%/*}
        case $part in
            ..) [[ $descending == 0 ]] || fail unsafe
                [[ $dest != "$root" ]] || fail outside
                dest=${dest%/*} ;;
            .|'') ;;
            *) dest+=/$part; descending=1 ;;
        esac
        [[ $rest == */* ]] || break
        rest=${rest#*/}
    done
}
if [[ -n $grant ]]; then
    [[ -n $raw && $raw == "$literal" && $expected == "$repo" ]] || fail changed
    private=$grant; common=$grant
    directory "$private"
    for entry in commondir gitdir worktrees; do
        [[ ! -L $private/$entry && ! -e $private/$entry ]] || fail worktree
    done
else
    if [[ -n $raw ]]; then
        resolve "$tree" "$raw"; private=$dest
    elif [[ -d $marker ]]; then
        private=$marker
    else
        pointer "$marker"; [[ $value == 'gitdir: '?* ]] || fail unsafe
        resolve "$tree" "${value#gitdir: }"; private=$dest
    fi
    directory "$private"; common=$private
    [[ ! -L $private/commondir ]] || fail unsafe
    if [[ -e $private/commondir ]]; then
        [[ -z $raw && -f $marker ]] || fail worktree
        pointer "$private/commondir"; resolve "$private" "$value"; common=$dest
        [[ ${private%/*} == "$common/worktrees" ]] || fail worktree
        directory "$common"
        [[ ! -L $common/commondir && ! -e $common/commondir ]] || fail worktree
        pointer "$private/gitdir"; resolve "$private" "$value"
        [[ $dest == "$marker" ]] || fail worktree
    fi
fi

validate() {
    local d=$1 entry text rc
    for entry in objects refs info objects/info objects/pack refs/heads refs/tags refs/remotes; do
        [[ ! -L $d/$entry && ( ! -e $d/$entry || -d $d/$entry ) ]] || fail unsafe
    done
    for entry in HEAD index packed-refs shallow info/attributes config; do
        [[ ! -L $d/$entry && ( ! -e $d/$entry || -f $d/$entry ) ]] || fail unsafe
    done
    for entry in config.worktree objects/info/alternates objects/info/http-alternates; do
        [[ ! -L $d/$entry && ! -e $d/$entry ]] || fail unsafe
    done
    if [[ -e $d/config ]]; then
        [[ -r $d/config ]] || fail denied
        if IFS= read -r -d '' -n 262145 text < "$d/config"; then fail unsafe; fi
        # Reject include, filters and relocation/partial-clone controls. Do
        # not send the repository configuration or Git diagnostics over SSH.
        [[ -n $GREP && -x $GREP ]] || fail failed
        printf '%s\n' "${text#$'\xef\xbb\xbf'}" | "$GREP" -aiE '^[[:space:]]*(\[[[:space:]]*(filter|include|includeif)[][:space:]."]|(worktree|alternaterefscommand|partialclone|promisor|worktreeconfig|objectformat|refstorage)([[:space:]=]|$))' >/dev/null
        rc=$?; [[ $rc == 1 ]] || fail unsafe
    fi
}
validate "$private"
if [[ $common != "$private" ]]; then validate "$common"; fi
[[ -f $private/HEAD && -d $common/objects && -d $common/refs ]] || fail unsafe
case $op:${args[0]-} in
    read:status|read:log|read:show) limit=2097152 ;;
    diff:diff|diff:show|add:diff) limit=409600 ;;
    *) fail bad ;;
esac
files=0
for arg in "${args[@]}"; do
    if [[ $files == 0 ]]; then
        if [[ $arg == -- ]]; then files=1; fi
        continue
    fi
    if [[ $op == add && $arg == /dev/null ]]; then continue; fi
    [[ -n $arg && $arg != /* ]] || fail bad
    tail=$arg; path=$tree
    while :; do
        part=${tail%%/*}; path+=/$part
        [[ -n $part && $part != .* && ! -L $path ]] || fail unsafe
        [[ -e $path ]] || break
        if [[ $tail != */* ]]; then
            [[ -f $path || ( $op == read && -d $path ) ]] || fail unsafe
            break
        fi
        [[ -d $path ]] || fail unsafe
        tail=${tail#*/}
    done
    if [[ $op == add ]]; then
        [[ -f $path && -n $STAT && $("$STAT" -c %s -- "$path") -le $limit ]] || fail large
    fi
done

# Allow shared read-only repositories owned by a colleague without weakening
# the user's global Git configuration. Only the already-authorized worktree
# and its validated metadata directory are trusted; never use a wildcard.
cmd=("$GIT" --no-optional-locks --no-pager --literal-pathspecs "--git-dir=$private" --work-tree=.
    -c safe.directory="$tree" -c safe.directory="$private" -c safe.directory="$common"
    -c core.hooksPath=/dev/null -c core.fsmonitor=false -c core.quotePath=false
    -c core.excludesFile=/dev/null -c core.attributesFile=/dev/null -c color.ui=false
    -c log.showSignature=false -c log.mailmap=false -c diff.orderFile=/dev/null
    -c diff.renameLimit=500 -c submodule.recurse=false -c i18n.logOutputEncoding=UTF-8 "${args[@]}")
if [[ -n $grant ]]; then
    # The Git package on Debian/Ubuntu already depends on system Perl. Use
    # its syscall bridge solely for Landlock on hosts with pre-2.41 setpriv.
    # No modules from HOME or the repository; never retry unsandboxed.
    [[ -n $UNAME && -n $PERL && -x $PERL ]] || fail isolation
    arch=$("$UNAME" -m)
    [[ ( $arch == x86_64 || $arch == aarch64 ) ]] || fail isolation
    fence='
        BEGIN { @INC = grep { m{^/usr/(lib|share)/} } @INC }
        use strict; use Fcntl qw(O_DIRECTORY O_NOFOLLOW);
        my ($arch,$tree,$store,$git) = splice(@ARGV,0,4);
        my $attr = pack("Q",32767); # ABI 3, through TRUNCATE
        my $rules = syscall(444,$attr,8,0);
        exit 125 if $rules < 0;
        sub allow {
            my ($fd,$mask) = @_;
            my $rule = pack("QL",$mask,$fd);
            exit 125 if $fd < 0 || syscall(445,$rules,1,$rule,0) != 0;
        }
        for my $dir ($tree,$store) {
            # openat2(O_PATH|O_CLOEXEC|O_DIRECTORY, RESOLVE_NO_SYMLINKS)
            my $how = pack("Q3",0x280000|O_DIRECTORY,0,4);
            allow(syscall(437,-100,$dir,$how,24),12);
        }
        sysopen(my $null,"/dev/null",O_NOFOLLOW) or exit 125;
        exit 125 unless -c $null && (stat($null))[6] == 259;
        allow(fileno($null),6);
        sub runtime {
            my ($file,$mask) = @_;
            return unless -f $file;
            sysopen(my $handle,$file,0) or exit 125;
            allow(fileno($handle),$mask);
        }
        runtime($git,5);
        runtime($arch eq "x86_64" ? "/lib64/ld-linux-x86-64.so.2" : "/lib/ld-linux-aarch64.so.1",5);
        runtime("/lib/ld-musl-$arch.so.1",5);
        for my $dir (qw(/lib64 /usr/lib64 /lib /usr/lib),"/lib/$arch-linux-gnu","/usr/lib/$arch-linux-gnu") {
            for my $lib (qw(libc.so.6 libpcre2-8.so.0 libz.so.1 libcrypto.so.3 libpthread.so.0 libdl.so.2)) {
                runtime("$dir/$lib",4);
            }
        }
        exit 125 if syscall($arch eq "x86_64" ? 157 : 167,38,1,0,0,0) != 0; # no_new_privs
        exit 125 if syscall(446,$rules,0) != 0;
        exec {$git} @ARGV; exit 125;
    '
    cmd=("$PERL" -e "$fence" -- "$arch" "$tree" "$private" "$GIT" "${cmd[@]}")
fi
cd -P -- "$tree" && [[ $PWD == "$tree" ]] || fail changed
# Bash strings cannot hold NULs. Bound the raw bytes first and use base64
# only inside this pipeline to measure the frame, not on the network.
encoded=$([[ -n $ENV && -n $TIMEOUT && -n $HEAD && -n $BASE64 ]] || exit 2
    "$ENV" -i LC_ALL=C PATH=/dev/null GIT_EXEC_PATH=/dev/null GIT_ASKPASS=/dev/null GIT_SSH_COMMAND=/dev/null \
    GIT_COMMON_DIR="$common" GIT_ALLOW_PROTOCOL= GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null \
    GIT_ATTR_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 GIT_NO_LAZY_FETCH=1 GIT_NO_REPLACE_OBJECTS=1 \
    "$TIMEOUT" -k 1 14 "${cmd[@]}" </dev/null | "$HEAD" -c "$((limit+1))" | "$BASE64" -w0
    codes=("${PIPESTATUS[@]}")
    (( codes[1] == 0 && codes[2] == 0 )) || exit 2
    exit "${codes[0]}")
rc=$?
bytes=$((${#encoded}/4*3))
if [[ $encoded == *== ]]; then (( bytes-=2 )); elif [[ $encoded == *= ]]; then (( bytes-=1 )); fi
(( bytes <= limit )) || fail large
case $rc in
    0) ;;
    1) [[ $op == add ]] || fail failed ;;
    124|137) fail timeout ;;
    125|126|127) fail isolation ;;
    *) fail failed ;;
esac
before=$repo; pointer_before=$raw
nearest
[[ $repo == "$before" && $raw == "$pointer_before" ]] || fail changed
prefix=$op$'\n'$repo$'\n'
printf 'Content-Length: %d\r\n\r\n%s' "$((bytes+${#prefix}))" "$prefix"
printf '%s' "$encoded" | "$BASE64" -d
