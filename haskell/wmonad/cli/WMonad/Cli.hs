{- | The @wmonad@ command line: what it asks for, parsed with cmdargs'
explicit modes, and its help text. Nothing here does IO.
-}
module WMonad.Cli (
    Command (..),
    BuildOutput (..),
    Backend (..),
    backendFromEnvironment,
    stockWmRole,
    HelpFor (..),
    parseCommand,
    helpFor,
    refusalTeaching,
) where

import Data.Kind (Type)
import Data.List (intercalate)
import Data.Maybe (isJust)
import Data.Text qualified as T
import System.Console.CmdArgs.Explicit (
    HelpFormat (HelpFormatDefault, HelpFormatOne),
    Mode (modeGroupFlags, modeHelpSuffix, modeNames),
    flagArg,
    flagHelpSimple,
    flagNone,
    helpText,
    mode,
    modeModes,
    modes,
    process,
    toGroup,
 )
import System.Console.CmdArgs.Text (TextFormat (Wrap), showText)
import WMonad.Cli.Control (
    LevelChange (ResetLevels, SetLevels, ShowLevels),
    Request (LogLevel),
    requestNamed,
    requestNames,
 )

-- | What the command line asks for.
type Command :: Type
data Command
    = -- | Print the help of @wmonad@ or of one subcommand.
      ShowHelp HelpFor
    | -- | Send a request to the running compositor.
      Send Request
    | -- | Build the config and start the compositor on the backend.
      Start Backend
    | {- | Build the config and start the compositor on the backend the
      environment calls for ('backendFromEnvironment'): what bare @wmonad@
      does.
      -}
      StartFromEnvironment
    | -- | Print the versions of wmonad's parts.
      ShowVersion
    | {- | Show the last session's log: the compositor's @log@ command, with
      these arguments, renders it.
      -}
      ShowLog [String]
    | {- | Run the stock WM, the defaults built into @wmonad@, as the
      compositor starts a WM. The front door starts it for a missing config.
      -}
      RunStockWm
    | -- | Build the config, as the compositor asks on mod+q.
      BuildConfig BuildOutput
    deriving stock (Eq, Show)

-- | How @wmonad build@ reports.
type BuildOutput :: Type
data BuildOutput
    = -- | Messages for a person, as @wmonad --nested@ shows them.
      BuildText
    | -- | One JSON object per line, for the compositor.
      BuildJson
    deriving stock (Eq, Show)

{- | The hidden subcommand that runs the stock WM, alone on the command
line. The parser reads it before the modes, so no help names it: only the
front door does, to the compositor.
-}
stockWmRole :: String
stockWmRole = "stock-wm"

-- | Where the compositor draws.
type Backend :: Type
data Backend
    = -- | In a window of the X11 session it runs in.
      Nested
    deriving stock (Eq, Show)

{- | The backend bare @wmonad@ starts, given the @DISPLAY@ and
@WAYLAND_DISPLAY@ it runs under: nested when either is set, as inside X11
or Wayland. With neither, it runs on a bare terminal, where the start on
the graphics card itself does not exist yet, and the error says so.
-}
backendFromEnvironment :: Maybe String -> Maybe String -> Either String Backend
backendFromEnvironment display waylandDisplay
    | isJust display || isJust waylandDisplay = Right Nested
    | otherwise =
        Left
            ( "neither DISPLAY nor WAYLAND_DISPLAY is set, so wmonad would start on the"
                <> " graphics card from this terminal, which arrives in milestone M4a."
                <> " To start a nested session, run `wmonad --nested` inside an X11 session."
            )

-- | Which help to print.
type HelpFor :: Type
data HelpFor
    = -- | The help of @wmonad@ itself.
      TopHelp
    | -- | The help of @wmonad msg@.
      MsgHelp
    | -- | The help of @wmonad version@.
      VersionHelp
    | -- | The help of @wmonad build@.
      BuildHelp
    deriving stock (Eq, Show)

{- | Read the arguments after the program name. A wrong command line gives
the message to show, without the help.
-}
parseCommand :: [String] -> Either String Command
parseCommand = \case
    [word] | word == stockWmRole -> Right RunStockWm
    word : args | word == logWord -> Right (ShowLog args)
    args -> process commandLine args >>= finish
  where
    finish = \case
        Parsed (ShowHelp for) -> Right (ShowHelp for)
        Parsed (Send request) -> Right (Send request)
        Parsed (Start backend) -> Right (Start backend)
        Parsed StartFromEnvironment -> Right StartFromEnvironment
        Parsed ShowVersion -> Right ShowVersion
        Parsed RunStockWm -> Right RunStockWm
        Parsed (ShowLog args) -> Right (ShowLog args)
        Parsed (BuildConfig output) -> Right (BuildConfig output)
        Msg MsgArgs{msgName = Nothing} -> Left "wmonad msg needs a REQUEST"
        Msg MsgArgs{msgName = Just name, msgDirectives, msgReset} ->
            Send <$> (readRequest name >>= withArguments name (reverse msgDirectives) msgReset)

-- | The help text of @wmonad@ or of a subcommand, wrapped at 80 columns.
helpFor :: HelpFor -> String
helpFor = \case
    TopHelp -> render commandLine
    MsgHelp -> render msgMode
    VersionHelp -> render versionMode
    BuildHelp -> render buildMode
  where
    render :: Mode Parse -> String
    render = showText (Wrap 80) . helpText [] HelpFormatDefault

{- | The usage line of the deepest command the arguments name, and where
its help is, for a refusal to teach the command it stopped in.
-}
refusalTeaching :: [String] -> String
refusalTeaching args =
    unlines
        [ "Usage: " <> unwords (parents <> usageLine)
        , "Run `" <> unwords ("wmonad" : named <> ["--help"]) <> "` for more."
        ]
  where
    (named, found) = modeAt args commandLine
    parents = ["wmonad" | not (null named)]
    usageLine = take 1 (lines (showText (Wrap 80) (helpText [] HelpFormatOne found)))

{- | Walk the modes by their names, and give the names walked and the mode
reached. A word that names no mode stops the walk.
-}
modeAt :: [String] -> Mode a -> ([String], Mode a)
modeAt path current = case path of
    word : deeper
        | found : _ <- filter ((word `elem`) . modeNames) (modeModes current) ->
            let (names, deepest) = modeAt deeper found in (word : names, deepest)
    _ -> ([], current)

-- | The command line while it is read: a request may not be named yet.
type Parse :: Type
data Parse
    = -- | A finished command.
      Parsed Command
    | -- | @wmonad msg@, with its words and flags not yet checked.
      Msg MsgArgs

-- | What @wmonad msg@ was given, while it is read.
type MsgArgs :: Type
data MsgArgs = MsgArgs
    { msgName :: Maybe String
    -- ^ The request's name, the first word.
    , msgDirectives :: [String]
    -- ^ The words after it, the last first.
    , msgReset :: Bool
    -- ^ Whether @--reset@ was given.
    }

-- | @wmonad@ and its subcommands.
commandLine :: Mode Parse
commandLine =
    (modes "wmonad" (Parsed StartFromEnvironment) "wmonad - a tiling window manager for Wayland" [buildMode, logMode, msgMode, versionMode])
        { modeHelpSuffix =
            [ "With no command, wmonad builds the config in ~/.config/wmonad and starts a session: nested in a window when DISPLAY or WAYLAND_DISPLAY is set, as --nested does. Starting from a bare terminal arrives in milestone M4a."
            , "The config folder is ~/.config/wmonad, or the folder WMONAD_CONFIG_DIR names when it is set."
            ]
        , modeGroupFlags =
            toGroup
                [ flagNone
                    ["nested"]
                    (const (Parsed (Start Nested)))
                    "Build the config in ~/.config/wmonad, or in WMONAD_CONFIG_DIR, then start the compositor in a window with it"
                , flagNone ["version"] (const (Parsed ShowVersion)) "Print the versions of wmonad's parts, as wmonad version does"
                , flagHelpSimple (const (Parsed (ShowHelp TopHelp)))
                ]
        }

{- | The subcommand that shows the last session's log. The parser hands
its words to the compositor unread, which reads its flags and prints its
help.
-}
logWord :: String
logWord = "log"

{- | @wmonad log@, for the help that lists the subcommands. 'parseCommand'
takes @log@'s words first, so only a prefix such as @wmonad lo@ reaches
this mode, which passes its words on in order. A flag after such a prefix
is refused here, since this mode knows no flags.
-}
logMode :: Mode Parse
logMode =
    mode
        logWord
        (Parsed (ShowLog []))
        ( "Show the running session's log, or the last session's, as the compositor's stderr shows it."
            <> " Run wmonad log --help for its flags: --follow, --filter DIRECTIVES, --json, --last N, --since SPAN, --event N, --since-event N and --window N."
        )
        (flagArg addLogWord "[FLAGS...]")
        []

-- | Add a word to the ones @wmonad log@ passes on.
addLogWord :: String -> Parse -> Either String Parse
addLogWord word = \case
    Parsed (ShowLog args) -> Right (Parsed (ShowLog (args <> [word])))
    other -> Right other

-- | @wmonad build@.
buildMode :: Mode Parse
buildMode =
    mode
        "build"
        (Parsed (BuildConfig BuildText))
        ( "Build the config in ~/.config/wmonad, or in WMONAD_CONFIG_DIR, into the WM that the next start"
            <> " runs, as mod+q does, and say how it went. Exits 1 when the build"
            <> " fails or there is no config to build."
        )
        (flagArg (\word _ -> Left ("wmonad build takes no arguments, not " <> show word)) "")
        [ flagNone ["json"] (const (Parsed (BuildConfig BuildJson))) "Print each step and the result as one JSON object per line, for the compositor"
        , flagHelpSimple (const (Parsed (ShowHelp BuildHelp)))
        ]

-- | @wmonad version@.
versionMode :: Mode Parse
versionMode =
    mode
        "version"
        (Parsed ShowVersion)
        ( "Print the versions of the front door, the library, the GHC that built"
            <> " them, the protocol, and the compositor on PATH. Exits 1 when the"
            <> " compositor cannot say its version."
        )
        (flagArg (\word _ -> Left ("wmonad version takes no arguments, not " <> show word)) "")
        [flagHelpSimple (const (Parsed (ShowHelp VersionHelp)))]

-- | @wmonad msg REQUEST@.
msgMode :: Mode Parse
msgMode =
    mode
        "msg"
        (Msg MsgArgs{msgName = Nothing, msgDirectives = [], msgReset = False})
        ( "Send REQUEST to the running compositor and print its reply as one"
            <> " JSON line. REQUEST is one of: "
            <> knownRequests
            <> ". log-level alone prints the live log filter; with DIRECTIVES,"
            <> " such as comp.input=debug wm=trace, it changes the filter, and"
            <> " with --reset it restores the filter the session started with."
            <> " settled replies once the WM has answered every event so far."
            <> " dump-trace writes the flight recorder's ring to a trace file"
            <> " and prints its path."
            <> " errors prints the errors and warnings the compositor kept, newest"
            <> " last, each with its WMONAD code, and how many it dropped."
            <> " Every request gives up after five seconds."
            <> " Exits 1 when the compositor refuses it, 2 on a wrong command"
            <> " line, and 3 when the session cannot be found or no reply comes."
        )
        (flagArg setArgument "REQUEST [DIRECTIVES...]")
        [ flagNone ["reset"] setReset "log-level: restore the filter the session started with"
        , flagHelpSimple (const (Parsed (ShowHelp MsgHelp)))
        ]

{- | Take the request's name, then each of its directives, from the
command line. After @--help@ the words change nothing: the help shows.
-}
setArgument :: String -> Parse -> Either String Parse
setArgument word = \case
    Msg args@MsgArgs{msgName = Nothing} -> Right (Msg args{msgName = Just word})
    Msg args -> Right (Msg args{msgDirectives = word : msgDirectives args})
    help -> Right help

-- | Note @--reset@. After @--help@ it changes nothing: the help shows.
setReset :: Parse -> Parse
setReset = \case
    Msg args -> Msg args{msgReset = True}
    help -> help

{- | The request with its directives and @--reset@, or why they do not
fit it. Directives given as several words join into one list, as the
compositor reads them.
-}
withArguments :: String -> [String] -> Bool -> Request -> Either String Request
withArguments name directives reset = \case
    LogLevel _ -> case (directives, reset) of
        ([], False) -> Right (LogLevel ShowLevels)
        (_, False) -> Right (LogLevel (SetLevels (T.pack (intercalate "," directives))))
        ([], True) -> Right (LogLevel ResetLevels)
        (_, True) -> Left "wmonad msg log-level takes DIRECTIVES or --reset, not both"
    request -> case (directives, reset) of
        ([], False) -> Right request
        (_ : _, _) ->
            Left
                ( "wmonad msg takes one REQUEST, and "
                    <> name
                    <> " takes no DIRECTIVES; only log-level does"
                )
        ([], True) -> Left ("--reset is for wmonad msg log-level only, not " <> name)

-- | The request with this name, or a message that lists the known ones.
readRequest :: String -> Either String Request
readRequest name =
    maybe
        (Left ("unknown request " <> show name <> "; the requests are: " <> knownRequests))
        Right
        (requestNamed name)

-- | Every request name, for help and errors.
knownRequests :: String
knownRequests = intercalate ", " requestNames
