# Records demo.gif: the menu's first run in an empty home folder, with only the tools that come
# with the system on PATH. Your own menu, shell history and tools are never read.
#
#   cargo build --release && vhs demo.tape

Output demo.gif

Set Shell "bash"
Set FontSize 18
Set Width 1160
Set Height 640
Set Theme "Catppuccin Mocha"
Set WindowBar Colorful
Set Padding 16
Set TypingSpeed 90ms
Set Framerate 12

Hide
Type "demo=$(mktemp -d) && cp target/release/start-tui $demo/ && cd $demo"
Enter
Type "env -i HOME=$demo TERM=$TERM LANG=en_US.UTF-8 PATH=$demo:/usr/bin:/bin PS1='$ ' bash --norc --noprofile"
Enter
Sleep 500ms
Ctrl+L
Sleep 300ms
Show

Type "start-tui"
Sleep 400ms
Enter
Sleep 3s

# Down the categories, then into the tools of one
Down
Sleep 900ms
Down
Sleep 900ms
Right
Sleep 1500ms
Down
Sleep 1500ms

# Search every tool at once
Type "/"
Sleep 700ms
Type "vi"
Sleep 2s
Escape
Sleep 700ms

# Try two themes
Type "T"
Sleep 1200ms
Type "T"
Sleep 1500ms

Type "q"
Sleep 800ms
