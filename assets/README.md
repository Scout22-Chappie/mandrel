# Studio Small 08

[Studio Small 08](https://polyhaven.com/a/studio_small_08) by Sergej Majboroda, [Poly Haven CC0](https://polyhaven.com/license).

The bundled [1K Radiance RGBE source](https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/1k/studio_small_08_1k.hdr) is unchanged. Its SHA-256 is `F6A989F89432EB4EEE3191364A9C1CEED195C4EC3544173A3C04FD96CB91D0BA`. Only the environment lighting comes from this asset. The lamp geometry and surface maps are built locally.

The renderer embeds `studio_small_08_1k.mqi` for this historical lighting preset. The original remains available to check every sample. MQI1 stores width, height and the fractional bit count as three little-endian unsigned 32-bit integers after the four-byte signature. Every RGB pixel is three little-endian unsigned Q8.24 integers. The converter rejects unrepresentable values. No resampling or lighting integration is performed.

```powershell
python -B assets/pack_radiance.py assets/studio_small_08_1k.hdr tmp/studio.mqi
Get-FileHash tmp/studio.mqi
```

The lossless MQI file has SHA-256 `97936BDFF1330143E151B9235F146CE08AFA5C3F4D6D19719A7E43932C18EA42`.
