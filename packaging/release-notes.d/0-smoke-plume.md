- Simulate large smoke clouds on the graphics card in real units (Simulation panel, "World-size
  plume"), at up to 32 million cells, with **Render detail** for folds finer than the cells.
- Heavy GPU renders are split into short pieces, which stops the driver from resetting the graphics
  card in the middle of a render.
- The final-frame denoiser no longer leaves white specks on dark objects seen through thin fog.
