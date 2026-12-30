//! The per-page restoration pipeline, built on [`super::Service::run`]. Owned by the
//! interface: detect, crop, reconstruct, composite, deblur, upscale and commit to the
//! variant store.
