A headless compositor (`wmonad-compositor --headless N`) now tells its
clients each time a frame passes, sixty times a second. A client that
waits for that before it draws again, such as a nested wmonad session,
drew one frame and then stopped.
