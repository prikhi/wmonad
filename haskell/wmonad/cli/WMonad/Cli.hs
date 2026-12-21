{- | The @wmonad@ command line: what it asks for, parsed with cmdargs'
explicit modes, and its help text. Nothing here does IO.
-}
module WMonad.Cli (
    Command (..),
    HelpFor (..),
    parseCommand,
    helpFor,
    refusalTeaching,
) where

import Data.Kind (Type)
import Data.List (intercalate)
import System.Console.CmdArgs.Explicit (
    HelpFormat (HelpFormatDefault, HelpFormatOne),
    Mode (modeGroupFlags, modeNames),
    flagArg,
    flagHelpSimple,
    helpText,
    mode,
    modeModes,
    modes,
    process,
    toGroup,
 )
import System.Console.CmdArgs.Text (TextFormat (Wrap), showText)
import WMonad.Runtime.Control (Request, requestName, requestNamed)

-- | What the command line asks for.
type Command :: Type
data Command
    = -- | Print the help of @wmonad@ or of one subcommand.
      ShowHelp HelpFor
    | -- | Send a request to the running compositor.
      Send Request
    deriving stock (Eq, Show)

-- | Which help to print.
type HelpFor :: Type
data HelpFor
    = -- | The help of @wmonad@ itself.
      TopHelp
    | -- | The help of @wmonad msg@.
      MsgHelp
    deriving stock (Eq, Show)

{- | Read the arguments after the program name. A wrong command line gives
the message to show, without the help.
-}
parseCommand :: [String] -> Either String Command
parseCommand args = process commandLine args >>= finish
  where
    finish = \case
        Parsed (ShowHelp for) -> Right (ShowHelp for)
        Parsed (Send request) -> Right (Send request)
        MsgWithout -> Left "wmonad msg needs a REQUEST"
        MsgWith name -> Send <$> readRequest name

-- | The help text of @wmonad@ or of a subcommand, wrapped at 80 columns.
helpFor :: HelpFor -> String
helpFor = \case
    TopHelp -> render commandLine
    MsgHelp -> render msgMode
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
    | -- | @wmonad msg@ with no request yet.
      MsgWithout
    | -- | @wmonad msg@ with the name of a request, not yet checked.
      MsgWith String

-- | @wmonad@ and its subcommands.
commandLine :: Mode Parse
commandLine =
    (modes "wmonad" (Parsed (ShowHelp TopHelp)) "wmonad - a tiling window manager for Wayland" [msgMode])
        { modeGroupFlags = toGroup [flagHelpSimple (const (Parsed (ShowHelp TopHelp)))]
        }

-- | @wmonad msg REQUEST@.
msgMode :: Mode Parse
msgMode =
    mode
        "msg"
        MsgWithout
        ( "Send REQUEST to the running compositor and print its reply as one"
            <> " JSON line. REQUEST is one of: "
            <> knownRequests
            <> ". Exits 1 when the compositor refuses it, 2 on a wrong command"
            <> " line, and 3 when no reply comes."
        )
        (flagArg setRequest "REQUEST")
        [flagHelpSimple (const (Parsed (ShowHelp MsgHelp)))]

-- | Take the request's name from the command line. A second one is an error.
setRequest :: String -> Parse -> Either String Parse
setRequest name = \case
    MsgWithout -> Right (MsgWith name)
    _ -> Left "wmonad msg takes one REQUEST"

-- | The request with this name, or a message that lists the known ones.
readRequest :: String -> Either String Request
readRequest name =
    maybe
        (Left ("unknown request " <> show name <> "; the requests are: " <> knownRequests))
        Right
        (requestNamed name)

-- | Every request name, for help and errors.
knownRequests :: String
knownRequests = intercalate ", " (map requestName [minBound .. maxBound])
