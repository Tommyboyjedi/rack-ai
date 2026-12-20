"""Generate a scoped Chat Completions body from two ordered local video frames."""

import argparse
import base64
import json
import math
from pathlib import Path
import subprocess

MAX_IMAGE_BYTES = 262144
SECONDS_PER_COMMAND = 30
FRAME_SIZE = 512


class VideoFrames:
    def __init__(self, path: Path):
        self.path = path.resolve(strict=True)
        if not self.path.is_file():
            raise ValueError("the video must be a local file")

    def content(self, prompt):
        duration = self.duration()
        parts = [{"type": "text", "text": prompt}]
        for fraction in (0.25, 0.75):
            timestamp = duration * fraction
            parts.extend((
                {"type": "text", "text": f"Video frame at {timestamp:.3f} seconds"},
                self.image_part(timestamp),
            ))
        return parts

    def duration(self):
        raw = self.run("ffprobe", "-select_streams", "V:0", "-show_entries",
                       "stream=duration:format=duration", "-of", "json", str(self.path))
        metadata = json.loads(raw)
        streams = metadata.get("streams", [])
        if not streams:
            raise ValueError("the file has no video stream")
        for value in (streams[0].get("duration"), metadata.get("format", {}).get("duration")):
            if value not in (None, "N/A"):
                seconds = float(value)
                if math.isfinite(seconds) and seconds > 0:
                    return seconds
        raise ValueError("the video has no finite positive duration")

    def image_part(self, timestamp):
        size = f"{FRAME_SIZE}:{FRAME_SIZE}"
        jpeg = self.run(
            "ffmpeg", "-nostdin", "-ss", f"{timestamp:.6f}", "-i", str(self.path),
            "-map", "0:V:0", "-frames:v", "1",
            "-vf", f"scale={size}:force_original_aspect_ratio=decrease,setsar=1",
            "-threads", "1", "-c:v", "mjpeg", "-q:v", "5", "-f", "image2pipe", "pipe:1",
        )
        if not 0 < len(jpeg) <= MAX_IMAGE_BYTES:
            raise ValueError("the sampled frame is empty or exceeds RackAI's image byte limit")
        encoded = base64.b64encode(jpeg).decode("ascii")
        return {"type": "image_url", "image_url": {"url": f"data:image/jpeg;base64,{encoded}"}}

    @staticmethod
    def run(program, *arguments):
        return subprocess.run(
            [program, "-v", "error", "-protocol_whitelist", "file,pipe", *arguments],
            check=True, stdout=subprocess.PIPE, timeout=SECONDS_PER_COMMAND,
        ).stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("video", type=Path)
    parser.add_argument("prompt")
    parser.add_argument("--model", default="qwen4-35b-a3b-ud-iq4_xs")
    parser.add_argument("--max-tokens", type=int, default=2048)
    args = parser.parse_args()
    try:
        if not 1 <= args.max_tokens <= 65536:
            raise ValueError("max-tokens must be between 1 and 65536")
        parts = VideoFrames(args.video).content(args.prompt)
        body = {"model": args.model, "messages": [{"role": "user", "content": parts}],
                "max_tokens": args.max_tokens}
        payload = json.dumps(body)
        if len(payload.encode("utf-8")) > 1024 * 1024:
            raise ValueError("the request exceeds 1 MiB")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{error}\n")
    print(payload)


if __name__ == "__main__":
    main()
