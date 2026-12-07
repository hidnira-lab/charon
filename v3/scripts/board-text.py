"""R2: render the Home board in EN, ID and ZH and dump every visible text run.

Usage: python -I v3/scripts/board-text.py <output folder>

Writes board-<lang>.png and runs-<lang>.tsv (x y w h size weight mono rrggbb
tracking text) from the local copy of the Design artifact. The render follows
the spec where the board CSS does not say it: Han falls back to Microsoft YaHei
UI in both font families, and Han runs have no letter spacing.
"""
import html
import json
import pathlib
import re
import shutil
import subprocess
import sys

ART = pathlib.Path(__file__).resolve().parents[2] / "v2/docs/design-artifact"
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"

DUMP = r"""
<script>
setTimeout(() => {
  const han = /[\u3000-\u9fff\uff00-\uffef]/;
  const walk = () => document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let w = walk(), n;
  while ((n = w.nextNode())) if (han.test(n.data)) n.parentElement.style.letterSpacing = '0px';
  const clipped = (el, r) => {
    for (; el; el = el.parentElement) {
      if (getComputedStyle(el).overflow === 'visible') continue;
      const c = el.getBoundingClientRect();
      if (r.top + r.height / 2 > c.bottom || r.left > c.right) return true;
    }
    return false;
  };
  const out = [];
  w = walk();
  while ((n = w.nextNode())) {
    const el = n.parentElement;
    if (!n.data.trim() || el.closest('script,style,pre,helmet')) continue;
    const s = getComputedStyle(el), range = document.createRange(), lines = [];
    for (let i = 0; i < n.data.length; i++) {
      range.setStart(n, i); range.setEnd(n, i + 1);
      const r = range.getClientRects()[0];
      if (!r || !r.width) continue; // collapsed spaces take no room
      let line = lines.find(l => Math.abs(l.top - r.top) < r.height / 2);
      if (!line) lines.push(line = { top: r.top, left: r.left, right: r.right, height: r.height, text: '' });
      line.left = Math.min(line.left, r.left); line.right = Math.max(line.right, r.right);
      line.text += n.data[i];
    }
    for (const l of lines) {
      if (!l.text.trim() || l.right <= l.left || clipped(el, l)) continue;
      const rgb = s.color.match(/\d+/g).slice(0, 3).map(v => (+v).toString(16).padStart(2, '0')).join('');
      let text = l.text.replace(/\s+/g, ' ');
      if (s.textTransform === 'uppercase') text = text.toUpperCase();
      out.push([l.left, l.top, l.right - l.left, l.height, parseFloat(s.fontSize), s.fontWeight,
        s.fontFamily.includes('Space Mono') ? 1 : 0, rgb, parseFloat(s.letterSpacing) || 0, text].join('\t'));
    }
  }
  const pre = document.createElement('pre');
  pre.id = 'runs'; pre.textContent = out.join('\n'); pre.hidden = true;
  document.body.appendChild(pre);
}, 4000);
</script>
"""


def edge(out, url, *args):
    return subprocess.run(
        [EDGE, "--headless=new", "--disable-gpu", f"--user-data-dir={out / 'edge-profile'}",
         "--hide-scrollbars", "--force-device-scale-factor=1", "--window-size=1024,768",
         "--virtual-time-budget=8000", *args, url],
        capture_output=True, timeout=90, check=True,
    ).stdout.decode("utf-8", "replace")


def main():
    out = pathlib.Path(sys.argv[1]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(ART / "artifact-type/dc-runtime.js", out / "support.js")
    board = (ART / "project/HomeDesktop.dc.html").read_text(encoding="utf-8")
    board = board.replace("font-family: Inter, system-ui, sans-serif",
                          "font-family: Inter, 'Microsoft YaHei UI', sans-serif")
    board = board.replace("font-family: 'Space Mono', monospace",
                          "font-family: 'Space Mono', Inter, 'Microsoft YaHei UI', monospace")
    props = re.search(r"data-props='(.*?)'", board, re.S)
    for code, lang in [("en", "English"), ("id", "Bahasa Indonesia"), ("zh", "中文")]:
        p = json.loads(props.group(1))
        p["language"]["default"], p["time"]["default"] = lang, "night"
        page = board[: props.start(1)] + json.dumps(p, ensure_ascii=False) + board[props.end(1):]
        file = out / f"home-{code}.html"
        file.write_text(page.replace("</body>", DUMP + "</body>"), encoding="utf-8")
        edge(out, file.as_uri(), f"--screenshot={out / f'board-{code}.png'}")
        dom = edge(out, file.as_uri(), "--dump-dom")
        runs = html.unescape(re.search(r'<pre id="runs"[^>]*>(.*?)</pre>', dom, re.S).group(1))
        # --dump-dom ends lines with CRLF; keep one LF per run.
        (out / f"runs-{code}.tsv").write_bytes("\n".join(runs.splitlines()).encode("utf-8"))
        print(code, len(runs.splitlines()), "runs")


if __name__ == "__main__":
    main()
