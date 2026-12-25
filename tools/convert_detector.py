"""Turns OmniParser's icon_detect_v3 (TorchScript, MIT) into a Core ML model.

Run once, with torch and coremltools installed and icon_detect_v3.pt in $WHEREZIT_MODELS.
"""
import os
import sys
from pathlib import Path

import coremltools as ct
import numpy as np
import torch

SIDE = 1280
STRIDES = (8, 16, 32)
MODELS = Path(os.environ["WHEREZIT_MODELS"])


class WithBoxes(torch.nn.Module):
    """Adds the decoding step, so the output is rows of x1, y1, x2, y2, score."""

    def __init__(self, model):
        super().__init__()
        self.model = model
        for i, stride in enumerate(STRIDES):
            n = SIDE // stride
            y, x = torch.meshgrid(torch.arange(n) + 0.5, torch.arange(n) + 0.5, indexing="ij")
            self.register_buffer(f"x{i}", x.reshape(1, -1))
            self.register_buffer(f"y{i}", y.reshape(1, -1))

    def forward(self, image):
        out = self.model(image)
        rows = []
        for i, stride in enumerate(STRIDES):
            n = (SIDE // stride) ** 2
            score = out[2 * i].sigmoid().reshape(1, n)
            left, top, right, bottom = out[2 * i + 1].reshape(1, 4, n).unbind(1)
            x, y = getattr(self, f"x{i}"), getattr(self, f"y{i}")
            rows.append(torch.stack(
                [(x - left) * stride, (y - top) * stride, (x + right) * stride, (y + bottom) * stride, score], -1))
        return torch.cat(rows, 1)


def main():
    torch.set_grad_enabled(False)
    model = WithBoxes(torch.jit.load(MODELS / "icon_detect_v3.pt", map_location="cpu").eval()).eval()
    example = torch.rand(1, 3, SIDE, SIDE)
    traced = torch.jit.trace(model, example, check_trace=False)
    converted = ct.convert(
        traced,
        inputs=[ct.TensorType(name="image", shape=example.shape, dtype=np.float32)],
        outputs=[ct.TensorType(name="boxes", dtype=np.float32)],
        compute_precision=ct.precision.FLOAT16,
        compute_units=ct.ComputeUnit.CPU_AND_GPU,
        minimum_deployment_target=ct.target.macOS14,
    )
    converted.save(str(MODELS / "icon_detect_v3.mlpackage"))

    expected = model(example).numpy()[0]
    got = converted.predict({"image": example.numpy()})["boxes"][0]
    score_gap = np.abs(expected[:, 4] - got[:, 4]).max()
    box_gap = np.abs(expected[:, :4] - got[:, :4]).mean()
    print(f"largest score difference {score_gap:.4f}, average box difference {box_gap:.2f} px")
    if score_gap > 0.05 or box_gap > 2:
        sys.exit("the converted model does not match the original")


main()
