When the nested window cannot open, the compositor's error now names the
cause underneath, such as a library that winit could not load, where it
said only "Failed to initialize an event loop".
