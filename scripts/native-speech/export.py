"""Build-time only. Run in a separate model output directory."""
import os

import torch as t
import torchaudio as ta
import funasr.models.sanm.encoder as enc
from funasr import AutoModel

a = AutoModel(
    model=os.environ["S"] + "/fa-zh",
    device="cpu",
    ncpu=4,
    disable_update=True,
    trust_remote_code=False,
)
front = a.kwargs["frontend"]
print("frontend", front.dither, front.cmvn.shape, flush=True)


class AlignmentModel(t.nn.Module):
    def __init__(self):
        super().__init__()
        self.encoder = a.model.encoder
        self.p = a.model.predictor
        self.mat = t.view_as_real(t.fft.rfft(t.eye(400), n=512)).reshape(400, -1)
        self.banks = ta.compliance.kaldi.get_mel_banks(
            80, 512, 16000, 20, 0, 100, -500, 1
        )[0].T

    def forward(self, x):
        ix = t.arange(0, x.size(0) - 399, 160)[:, None] + t.arange(400)
        f = x[ix] * 32768
        f = f - f.mean(1, keepdim=True)
        f = (f - 0.97 * t.cat([f[:, :1], f[:, :-1]], 1)) * t.hamming_window(
            400, periodic=False
        )
        spec = (f @ self.mat).reshape(-1, 257, 2).square().sum(-1)
        mel = (spec[:, :256] @ self.banks).clamp_min(1.1920929e-7).log()
        j = (t.arange(0, mel.shape[0], 6)[:, None] + t.arange(7) - 3).clamp(
            0, mel.shape[0] - 1
        )
        y = (mel[j].reshape(1, -1, 560) + front.cmvn[0]) * front.cmvn[1]
        e = self.encoder(y, t._shape_as_tensor(y)[1:2])[0]
        h = self.p.upsample_cnn(e.transpose(1, 2)).transpose(1, 2)
        h = self.p.blstm(h)[0]
        return (t.sigmoid(self.p.cif_output2(h)) * 0.25 - 0.01).relu().reshape(-1)


# Keep the single-stream length dynamic during ONNX tracing.
enc.make_pad_mask = (
    lambda lengths: t.arange(lengths[0]).unsqueeze(0) >= lengths[:, None]
)
m = AlignmentModel().eval()
t.onnx.export(
    m,
    t.randn(48000),
    "align.onnx",
    input_names=["audio"],
    output_names=["alpha"],
    dynamic_axes={"audio": {0: "n"}, "alpha": {0: "frames"}},
    opset_version=17,
)
