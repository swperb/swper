#!/bin/zsh
# Builds a browser preview of the real UI with a fake Mac bridge (mock-bridge.js).
# Needs a running llama-server:  tests/ui_preview/make.sh PORT KEY
# then serve this folder (python3 -m http.server -d tests/ui_preview) and open it.
# The generated files (including local-key.js) are throwaway; never ship them.
set -e; cd "${0:A:h}"
echo "window.__LOCAL = { port: ${1:?port}, key: '${2:?key}' };" > local-key.js
cp ../../web/{agent.js,app.js,overnight.js,bar.js,style.css} .
sed 's#<script src="agent.js"></script>#<script src="local-key.js"></script><script src="mock-bridge.js"></script><script src="agent.js"></script>#' ../../web/index.html > index.html
