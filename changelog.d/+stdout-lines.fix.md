What a config writes on stdout, such as a `putStrLn` while debugging, now
reaches the log line by line. Before, it could arrive late or be lost.
