"""Run against a fresh Chrome profile with a two-page HTTP fixture."""
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
import threading
import time


class Pages(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/start":
            self.send_response(302)
            self.send_header("Location", "/home")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        page = '<main>First page</main><a href="/next">Next</a>' * 2
        self.wfile.write((page if self.path == "/home" else "<main>Second page</main>").encode())


def test():
    chrome = os.environ.get("CHROME", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Pages) as site:
        threading.Thread(target=site.serve_forever, daemon=True).start()
        port_file = Path(tmp, "DevToolsActivePort")
        process = subprocess.Popen([chrome, "--headless", "--disable-gpu", "--disable-extensions",
                                    "--remote-debugging-port=0", f"--user-data-dir={tmp}", "about:blank"],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if port_file.exists():
                    break
                time.sleep(0.1)
            port, path = port_file.read_text().splitlines()
            base = f"http://127.0.0.1:{site.server_port}"
            script = Path(tmp, "test.bs")
            script.write_text(f"""open {base}/start
wait text main
print [location] [text main]
set links [links -same-origin -unique -limit 3]
foreach url $links {{
    open $url
    wait text main
    print [location] [text main]
}}
""")
            command = ["target/release/bs", "--endpoint", f"ws://127.0.0.1:{port}{path}", str(script)]
            result = subprocess.run(command, check=True, text=True, capture_output=True, timeout=30)
            assert result.stdout.splitlines() == [f"{base}/home\tFirst page", f"{base}/next\tSecond page"], result
            html = Path(tmp, "task.html")
            html.write_text("""<form><label for="task">New task</label><input id="task"><button>Save</button></form><input type="checkbox" id="done"><output></output>
                <script>const output = document.querySelector('output');
                output.textContent = localStorage.task || 'ready';
                document.querySelector('form').onsubmit = event => { event.preventDefault();
                output.textContent = localStorage.task = document.querySelector('#task').value; };</script>""")
            script.write_text(f'''preview "{html}"
wait text output
expect [text 'label[for=task]'] 'New task'
expect [text 'form label'] "New task"
fill #task "task #1"
press Enter
expect [text output] "task #1"
focus #done
press Space
expect [checked #done] true
click #done
expect [checked #done] false
reload
wait text output
expect [text output] "task #1"
print [location] [text output]
''')
            result = subprocess.run(command, check=True, text=True, capture_output=True, timeout=30)
            assert result.stdout.strip() == "http://browserscript-preview.invalid/\ttask #1", result
            script.write_text('expect [text output] "wrong value"\n')
            error = subprocess.run(command, text=True, capture_output=True, timeout=5)
            assert error.returncode and "line 1: expected" in error.stderr, error
            for source, hint in [
                ("expect [text label[for=task]] 'New task'", "quote selectors containing brackets"),
                ("expect [text form label] 'New task'", "quote a selector containing spaces"),
                ("expect [text h1] Soma TODO", "quote multiword values"),
            ]:
                script.write_text(source)
                error = subprocess.run(command, text=True, capture_output=True, timeout=5)
                assert error.returncode and "line 1:" in error.stderr and hint in error.stderr, error
            script.write_text('wait text ".missing" -timeout 100ms\n')
            error = subprocess.run(command, text=True, capture_output=True, timeout=5)
            assert error.returncode and "line 1: timed out" in error.stderr, error
        finally:
            process.terminate()
            process.wait(timeout=10)
            site.shutdown()


if __name__ == "__main__":
    test()
