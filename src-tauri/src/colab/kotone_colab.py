#@title ▶ แปลเกมด้วย Kotone {display-mode: "form"}
# Translates one game's lines on the GPU of this Colab machine and gives back a result file.
# Kotone writes this notebook with the game's lines in WORK and reads the result file. Nothing here
# is reachable from outside the machine.
import base64, concurrent.futures, gzip, hashlib, json, os, re, subprocess, sys, tarfile, threading, time
import urllib.error, urllib.request

# The game's lines, packed. "open" lines are translated; the others are shown to the AI as context.
WORK = "{{KOTONE_WORK}}"

FOLDER = os.environ.get("KOTONE_FOLDER", "/content/kotone")
SERVER = os.environ.get("KOTONE_SERVER", "http://127.0.0.1:8080")
# llama.cpp for the CUDA version of Colab's machines, and the libraries it needs.
ENGINE = [
    ("https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-ubuntu-cuda-12.8-x64.tar.gz",
     231041958, "cf3216ad10c759152cefae78fd99ed06c3463a0fbe0ca90d03acf237cf666742"),
    ("https://github.com/ggml-org/llama.cpp/releases/download/b13171/cudart-llama-b13171-bin-ubuntu-cuda-12.8-x64.tar.gz",
     594373580, "ae71fc04fd352174d58f64280ffec8fef0b082e78abab54cf32b711581878699"),
]
# The first model whose memory the GPU has is used.
MODELS = [
    {"name": "Gemma 4 E4B", "memory_mib": 0, "file": "gemma-4-E4B-it-Q4_K_M.gguf",
     "url": "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/e94c24b011f4856384db27f286b4f5a5414c861b/gemma-4-E4B-it-Q4_K_M.gguf",
     "size": 4977169568, "sha256": "519b9793ed6ce0ff530f1b7c96e848e08e49e7af4d57bb97f76215963a54146d"},
]
WORKERS = 4
BATCH_LINES = 8
CONTEXT_LINES = 6
CONTEXT_TOKENS = 8192
TRIES = 3

TOKEN = re.compile(r"KOTONE_TOKEN_[0-9A-F]+_[0-9]+")
THAI = re.compile(r"[฀-๿]")
MIXED_WORD = re.compile(r"[A-Za-z][\u0e00-\u0e4f]|[\u0e00-\u0e4f][A-Za-z]")
SOURCE_SCRIPT = re.compile(r"[぀-ヿ㐀-䶿一-鿿]")


class Stop(Exception):
    """A problem the user can read and act on."""


def say(text, again=False):
    print(("\r" if again else "") + text, end="" if again else "\n", flush=True)


def find_gpu():
    try:
        out = subprocess.run(["nvidia-smi", "--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
                             capture_output=True, text=True, timeout=30).stdout.strip()
        name, memory = out.splitlines()[0].rsplit(",", 1)
        return name.strip(), int(memory)
    except (OSError, ValueError, IndexError, subprocess.SubprocessError):
        raise Stop("เครื่องนี้ไม่มีการ์ดจอ\nไปที่เมนู รันไทม์ (Runtime) > เปลี่ยนประเภทรันไทม์ (Change runtime type) "
                   "> เลือก T4 GPU > บันทึก แล้วกด เรียกใช้ทุกเซลล์ (Run all) อีกครั้ง") from None


def download(url, path, size, sha256, label):
    """Fetches a file once, goes on after a break, and checks that it is the expected one."""
    if os.path.exists(path):
        return
    part = path + ".part"
    for attempt in range(6):
        have = os.path.getsize(part) if os.path.exists(part) else 0
        if have < size:
            request = urllib.request.Request(url, headers={"Range": f"bytes={have}-", "User-Agent": "Kotone"})
            try:
                with urllib.request.urlopen(request, timeout=60) as answer, open(part, "ab" if answer.status == 206 else "wb") as file:
                    have = have if answer.status == 206 else 0
                    shown = 0
                    while chunk := answer.read(1 << 20):
                        file.write(chunk)
                        have += len(chunk)
                        if time.time() - shown > 1:
                            shown = time.time()
                            say(f"กำลังดาวน์โหลด{label} {have * 100 // size}%   ", again=True)
            except (OSError, urllib.error.URLError) as error:
                say(f"\nการดาวน์โหลดสะดุด ({error}) กำลังลองต่อ")
                time.sleep(min(30, 3 * (attempt + 1)))
                continue
        digest = hashlib.sha256()
        with open(part, "rb") as file:
            while chunk := file.read(1 << 24):
                digest.update(chunk)
        if digest.hexdigest() == sha256:
            os.replace(part, path)
            say(f"กำลังดาวน์โหลด{label} 100%   ", again=True)
            say("")
            return
        os.remove(part)
    raise Stop(f"ดาวน์โหลด{label}ไม่สำเร็จ ลองกด เรียกใช้ทุกเซลล์ (Run all) อีกครั้ง")


def ready():
    try:
        with urllib.request.urlopen(SERVER + "/health", timeout=3) as answer:
            return answer.status == 200
    except (OSError, urllib.error.URLError):
        return False


def start_ai():
    """Starts the model on this machine only. Returns its name."""
    gpu, memory = find_gpu()
    model = next(item for item in MODELS if memory >= item["memory_mib"])
    say(f"การ์ดจอ: {gpu} ({memory // 1024} GB)  โมเดล: {model['name']}")
    engine = os.path.join(FOLDER, "engine")
    for url, size, sha256 in ENGINE:
        archive = os.path.join(FOLDER, url.rsplit("/", 1)[1])
        download(url, archive, size, sha256, "ตัวรัน AI ")
        done = archive + ".unpacked"
        if not os.path.exists(done):
            with tarfile.open(archive) as files:
                files.extractall(engine, filter="data")
            open(done, "w").close()
    path = os.path.join(FOLDER, model["file"])
    download(model["url"], path, model["size"], model["sha256"], "โมเดลแปลภาษา ")
    folders = {folder for folder, _, files in os.walk(engine) if any(".so" in file for file in files)}
    program = next(os.path.join(folder, "llama-server") for folder, _, files in os.walk(engine) if "llama-server" in files)
    os.chmod(program, 0o755)
    say("กำลังเปิด AI (ราว 1-2 นาที)")
    log = open(os.path.join(FOLDER, "engine.log"), "wb")
    server = subprocess.Popen(
        [program, "-m", path, "--host", "127.0.0.1", "--port", SERVER.rsplit(":", 1)[1], "-ngl", "999", "-fa", "auto",
         "-np", str(WORKERS), "-c", str(CONTEXT_TOKENS * WORKERS)],
        stdout=log, stderr=log, env={**os.environ, "LD_LIBRARY_PATH": ":".join(sorted(folders))})
    until = time.time() + 600
    while not ready():
        if server.poll() is not None or time.time() > until:
            with open(os.path.join(FOLDER, "engine.log"), encoding="utf-8", errors="replace") as file:
                say("".join(file.readlines()[-15:]))
            raise Stop("เปิด AI ไม่สำเร็จ ลองไปที่เมนู รันไทม์ (Runtime) > ยกเลิกการเชื่อมต่อและลบรันไทม์ "
                       "(Disconnect and delete runtime) แล้วกด เรียกใช้ทุกเซลล์ (Run all) อีกครั้ง")
        time.sleep(1)
    return model["name"]


def problem_with(source, text):
    """Why Kotone would refuse `text`, in the words it uses towards a model, or None."""
    if not text.strip():
        return "The model returned an empty translation."
    if TOKEN.findall(source) != TOKEN.findall(text):
        return "The translation dropped, changed, reordered or added a protected placeholder."
    plain = TOKEN.sub(" ", text)
    if SOURCE_SCRIPT.search(plain):
        return "The translation still contains Japanese kana or CJK ideographs."
    thai = len(THAI.findall(plain))
    other = sum(1 for letter in plain if letter.isalpha() and not THAI.match(letter))
    if thai <= other:
        return "Less than half of the letters in the translation are Thai."
    if MIXED_WORD.search(plain):
        return "The translation contains a word that mixes Latin and Thai letters."
    if len(text) > 4 * len(source) + 40:
        return "The translation is far longer than the source line."
    return None


def ask(prompt, payload):
    body = {
        "messages": [{"role": "system", "content": prompt}, {"role": "user", "content": json.dumps(payload, ensure_ascii=False)}],
        "temperature": 0.2,
        "max_tokens": 2048,
        "chat_template_kwargs": {"enable_thinking": False},
        "response_format": {"type": "json_object"},
    }
    request = urllib.request.Request(SERVER + "/v1/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=300) as answer:
        text = json.load(answer)["choices"][0]["message"]["content"].strip()
    if text.startswith("```"):
        text = text.strip("`").removeprefix("json")
    lines = json.loads(text)["translations"]
    return {line["id"]: line["translation"] for line in lines if isinstance(line.get("translation"), str)}


class Translation:
    def __init__(self, work, result_path):
        self.work = work
        self.path = result_path
        self.lock = threading.Lock()
        self.stopped = threading.Event()
        self.result = {"format": "kotone-colab-result", "version": 1, "job_id": work["job_id"], "model": "", "translations": {}, "problems": {}}
        # Pressing Run all again in the same session goes on where the last run ended.
        if os.path.exists(result_path):
            with open(result_path, encoding="utf-8") as file:
                saved = json.load(file)
            if saved.get("job_id") == work["job_id"]:
                self.result["translations"] = saved["translations"]
        self.total = sum("open" in line for lines in work["files"] for line in lines)
        self.began = time.time()
        self.before = len(self.result["translations"])

    def known(self, line):
        return line.get("translation") or self.result["translations"].get(line["id"])

    def save(self, translations, problems):
        with self.lock:
            self.result["translations"].update(translations)
            self.result["problems"].update(problems)
            for done in translations:
                self.result["problems"].pop(done, None)
            with open(self.path + ".tmp", "w", encoding="utf-8") as file:
                json.dump(self.result, file, ensure_ascii=False)
            os.replace(self.path + ".tmp", self.path)
            done = len(self.result["translations"])
            spent = time.time() - self.began
            new = done - self.before
            left = f" เหลือราว {max(1, round(spent / new * (self.total - done) / 60))} นาที" if new >= 20 else ""
            say(f"แปลแล้ว {done:,} จาก {self.total:,} บรรทัด ({done * 100 // max(1, self.total)}%){left}      ", again=True)

    def translate_batch(self, lines, context, speakers):
        """Translates the lines of one batch; what fails the checks is asked again with the reason."""
        open_lines = {line["id"]: line for line in lines}
        rejected = {}
        names = {line.get("speaker") for line in lines + context} - {None}
        for _ in range(TRIES):
            alias = {f"u{index + 1}": line_id for index, line_id in enumerate(open_lines)}
            items = []
            for short, line_id in alias.items():
                item = {"id": short, "text": open_lines[line_id]["text"]}
                if open_lines[line_id].get("speaker"):
                    item["speaker"] = open_lines[line_id]["speaker"]
                if line_id in rejected:
                    item["rejected_translation"], item["problem"] = rejected[line_id]
                items.append(item)
            payload = {"target_language": "th", "items": items}
            if context:
                payload["context"] = [{key: value for key, value in (("speaker", line.get("speaker")), ("text", line["text"]), ("translation", self.known(line))) if value} for line in context]
            glossary = [entry for entry in speakers if entry["name"] in names]
            if glossary:
                payload["glossary"] = glossary
            try:
                answer = ask(self.work["prompt"], payload)
            except (KeyError, TypeError, ValueError, OSError, urllib.error.URLError):
                if self.stopped.wait(1):
                    return
                answer = {}
            good = {}
            for short, line_id in alias.items():
                text = answer.get(short)
                if text is None:
                    continue
                problem = problem_with(open_lines[line_id]["text"], text)
                if problem is None:
                    good[line_id] = text
                else:
                    rejected[line_id] = (text, problem)
            for line_id in good:
                del open_lines[line_id]
            self.save(good, {line_id: rejected.get(line_id, ("", "The model gave no answer."))[1] for line_id in open_lines})
            if not open_lines or self.stopped.is_set():
                return

    def translate_file(self, lines):
        """Lines of one game file go in order, so each batch sees how the lines before it were translated."""
        waiting = [index for index, line in enumerate(lines) if "open" in line and not self.known(line)]
        for start in range(0, len(waiting), BATCH_LINES):
            if self.stopped.is_set():
                return
            batch = waiting[start:start + BATCH_LINES]
            context = lines[max(0, batch[0] - CONTEXT_LINES):batch[0]]
            self.translate_batch([lines[index] for index in batch], context, self.work["glossary"])

    def run(self):
        # The longest files first, so that the last minutes are not spent on one of them.
        files = sorted(self.work["files"], key=len, reverse=True)
        with concurrent.futures.ThreadPoolExecutor(WORKERS) as pool:
            tasks = [pool.submit(self.translate_file, lines) for lines in files]
            try:
                for task in concurrent.futures.as_completed(tasks):
                    task.result()
            except BaseException:
                self.stopped.set()
                raise


def main():
    work = json.loads(gzip.decompress(base64.b64decode(WORK)))
    os.makedirs(FOLDER, exist_ok=True)
    translation = Translation(work, os.path.join(FOLDER, work["result_file"]))
    say(f"เกม: {work['game']}  ({translation.total:,} บรรทัด)")
    try:
        translation.result["model"] = "" if ready() else start_ai()
        translation.run()
        left = translation.total - len(translation.result["translations"])
        say(f"\nแปลเสร็จแล้ว" + (f" เหลือ {left:,} บรรทัดที่ยังไม่ผ่านการตรวจ" if left else ""))
    except KeyboardInterrupt:
        say("\nหยุดแล้ว ไฟล์นี้มีเฉพาะบรรทัดที่แปลไปแล้ว")
    except Stop as problem:
        say(f"\n{problem}")
        return
    if translation.result["translations"]:
        say(f"กำลังดาวน์โหลดไฟล์คำแปล {work['result_file']} แล้วกลับไปที่ Kotone ได้เลย")
        try:
            from google.colab import files
        except ImportError:
            return
        files.download(translation.path)


if __name__ == "__main__":
    main()
