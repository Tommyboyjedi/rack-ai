"""Qualified CPU encoder configuration and ready protocol fencing."""
from pathlib import Path
import importlib

COUNT_PROTOCOL = "rackai-count-v1"
ENCODE_PROTOCOL = "strata-own-encode-v1"


class VisionConfiguration:
    @staticmethod
    def validate(config):
        vision = config.get("vision")
        if vision is None:
            return
        fields = {"exe", "mmproj", "model", "gpu", "threads", "max_tokens"}
        if not isinstance(vision, dict) or set(vision) - {"count_protocol"} != fields:
            raise ValueError("only the qualified resident CPU vision configuration is supported")
        if vision.get("count_protocol", COUNT_PROTOCOL) not in (COUNT_PROTOCOL, ENCODE_PROTOCOL):
            raise ValueError("unrecognized vision counting protocol")
        if vision["gpu"] is not False or vision["threads"] != 16 or vision["max_tokens"] != 1024:
            raise ValueError("vision requires the qualified CPU placement and image budget")
        if "--vision" not in config.get("args", []):
            raise ValueError("the native engine must enable vision explicitly")
        for key in ("exe", "mmproj", "model"):
            path = Path(vision[key])
            if not path.is_absolute() or not path.is_file():
                raise ValueError("vision executable and artifacts must be prepared absolute paths")
        # Register only the five supported decoders and their normalization dependencies.
        for module in ("BmpImagePlugin", "GifImagePlugin", "JpegImagePlugin", "PngImagePlugin",
                       "WebPImagePlugin", "ImageOps", "TiffImagePlugin"):
            importlib.import_module(f"PIL.{module}")
        from PIL import Image
        if not hasattr(Image, "open"):
            raise ValueError("vision image decoding is unavailable")

    @staticmethod
    def install(runtime, config=None):
        protocol = (config or {}).get("count_protocol", COUNT_PROTOCOL)
        ready_method = "_await_ready" if hasattr(runtime.Vision, "_await_ready") else "_readline"
        original = getattr(runtime.Vision, ready_method)
        original_env = runtime.vision_env

        def read(vision, timeout, detail):
            line = original(vision, timeout, detail)
            if line.startswith("READY"):
                fields = line.strip().split()
                marker = "own" if protocol == ENCODE_PROTOCOL else "RACKAI_COUNT_V1"
                vision.rackai_count_protocol = len(fields) == 3 and fields[2] == marker
                vision.rackai_vision_protocol = protocol if vision.rackai_count_protocol else None
                if not vision.rackai_count_protocol:
                    raise RuntimeError("the image encoder lacks exact managed counting")
            return line

        def environment(config, values):
            result = original_env(config, values)
            if config.get("vision"):
                result = {**result, "CUDA_VISIBLE_DEVICES": "-1"}
            return result

        setattr(runtime.Vision, ready_method, read)
        runtime.vision_env = environment
