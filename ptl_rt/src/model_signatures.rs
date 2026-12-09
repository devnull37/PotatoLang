// M7 symbolic contracts for F9/M6. D is a shared f32/f64 dtype, I is i32/i64.
// These are additive metadata; the M3 primitive table remains unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelShapeRule {
    ConvNhwc,
    PoolNhwc,
    Attention,
    LastAxisNorm,
    Embedding,
    Preserve,
}
#[derive(Debug)]
pub struct ModelSignature {
    pub name: &'static str,
    pub params: &'static [&'static str],
    pub required: usize,
    pub shape: ModelShapeRule,
    pub signature: &'static str,
    pub constraints: &'static str,
}
pub static MODEL_SIGNATURES: &[ModelSignature] = &[
    ModelSignature {
        name: "conv2d",
        params: &["x", "weight", "bias", "stride", "padding"],
        required: 2,
        shape: ModelShapeRule::ConvNhwc,
        signature: "conv2d(x: tensor[D, (B, H, W, Cin)], weight: tensor[D, (Kh, Kw, Cin, Cout)], bias: tensor[D, (Cout)] | None=None, stride: int=1, padding: int=0) -> tensor[D, (B, Ho, Wo, Cout)]",
        constraints: "D=f32|f64; stride>0; padding>=0; Kh,Kw>0; Ho=max(0, floor((H+2*padding-Kh)/stride)+1); Wo analogous",
    },
    ModelSignature {
        name: "max_pool2d",
        params: &["x", "kernel", "stride"],
        required: 2,
        shape: ModelShapeRule::PoolNhwc,
        signature: "max_pool2d(x: tensor[D, (B, H, W, C)], kernel: int, stride: int | None=None) -> tensor[D, (B, Ho, Wo, C)]",
        constraints: "D=f32|f64; kernel,stride>0; default stride=kernel; Ho=max(0, floor((H-kernel)/stride)+1); Wo analogous",
    },
    ModelSignature {
        name: "attention",
        params: &["q", "k", "v", "mask"],
        required: 3,
        shape: ModelShapeRule::Attention,
        signature: "attention(q: tensor[D, (..., Q, Depth)], k: tensor[D, (..., K, Depth)], v: tensor[D, (..., K, VDepth)], mask: tensor | None=None) -> tensor[D, (..., Q, VDepth)]",
        constraints: "D=f32|f64; Depth>0; equal leading batch dimensions; mask bool or D, broadcasts to (...,Q,K); bool True allows; additive -inf excludes",
    },
    ModelSignature {
        name: "layer_norm",
        params: &["x", "weight", "bias", "eps"],
        required: 1,
        shape: ModelShapeRule::LastAxisNorm,
        signature: "layer_norm(x: tensor[D, (..., N)], weight: tensor[D, (N)] | None=None, bias: tensor[D, (N)] | None=None, eps: float=1e-5) -> tensor[D, (..., N)]",
        constraints: "D=f32|f64; N>0; finite eps>0; population variance over last axis",
    },
    ModelSignature {
        name: "embedding",
        params: &["weight", "indices"],
        required: 2,
        shape: ModelShapeRule::Embedding,
        signature: "embedding(weight: tensor[D, (Vocabulary, Features)], indices: tensor[I, (...)]) -> tensor[D, (..., Features)]",
        constraints: "D=f32|f64; I=i32|i64; each index in [0,Vocabulary)",
    },
    ModelSignature {
        name: "dropout",
        params: &["x", "p", "train"],
        required: 2,
        shape: ModelShapeRule::Preserve,
        signature: "dropout(x: tensor[D, (...)], p: float, train: bool=True) -> tensor[D, (...)]",
        constraints: "D=f32|f64; finite 0<=p<=1; inverted scaling; eval/p=0/p=1 consume no RNG",
    },
];
