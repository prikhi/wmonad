{-# LANGUAGE OverloadedStrings #-}

{- | The WM's side of the hello on its socket
(@docs\/adr\/0034-the-transport-and-a-frozen-hello.md@).

The WM speaks first: the 'magic', then its 'Hello', which lists the
protocol version this build speaks. The compositor answers with the
magic and a @HelloAck@ followed by @SessionStart@, or with the magic and a
@HelloRefused@. The WM never refuses: on a refusal, on an Ack naming a
version it did not list, and on an answer that is not one, it exits.

'exchangeHello' runs the hello on the socket through the 'WmSocket'
effect. Everything else here is pure: it reads what has come.
-}
module WMonad.Runtime.Hello (
    -- * The hello
    ourVersions,
    hello,
    helloBytes,

    -- * The answer
    Agreed (..),
    readAnswer,

    -- * On the socket
    exchangeHello,

    -- * Failures
    HelloFailure (..),
    failureMessage,
) where

import Data.ByteString (ByteString)
import Data.Kind (Type)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32)
import Effectful (Eff, (:>))
import WMonad.Protocol.Generated.Session (Hello (Hello, helloBuild, helloVersions), HelloAck (HelloAck, helloAckMajor, helloAckMinor), HelloRefused (helloRefusedReason), HelloVersion (HelloVersion, helloVersionMajor, helloVersionMaxMinor), SessionStart, frameCap)
import WMonad.Protocol.Generated.Version qualified as Version
import WMonad.Protocol.Wire (Framed (frameType))
import WMonad.Runtime.Frame (Frame (frameNumber), FrameError, encodeFrame, frameMessage, helloCap, magic, takeFrame, takeMagic)
import WMonad.Runtime.Socket (WmSocket, receive, sendBytes)

-- | The versions this WM speaks: the schema's own, as @just gen@ derives it.
ourVersions :: [HelloVersion]
ourVersions = [HelloVersion{helloVersionMajor = Version.major, helloVersionMaxMinor = Version.minor}]

-- | The WM's hello.
hello :: Hello
hello = Hello{helloVersions = ourVersions, helloBuild = Nothing}

-- | The start of the WM's stream: the magic, then its hello.
helloBytes :: ByteString
helloBytes = magic <> encodeFrame hello

-- | The version both sides agreed on, and the session the compositor sent.
type Agreed :: Type
data Agreed = Agreed
    { agreedMajor :: !Word32
    -- ^ The major version.
    , agreedMinor :: !Word32
    -- ^ The minor version.
    , agreedStart :: !SessionStart
    -- ^ What the session is.
    }
    deriving stock (Eq, Show)

-- | Why the WM cannot run with this compositor, so it exits.
type HelloFailure :: Type
data HelloFailure
    = -- | The answer's bytes are not the magic and a frame of an answer.
      AnswerFrame !FrameError
    | -- | The compositor shares no major with this WM, for this reason.
      Refused !Text
    | -- | The Ack names this major and minor, which the WM did not list.
      NotListed !Word32 !Word32
    | -- | A frame of this type came where @SessionStart@ belongs.
      NoSessionStart !Word32
    | -- | The compositor closed its end before its answer came whole.
      AnswerEnded
    deriving stock (Eq, Show)

{- | The compositor's answer from the start of its stream, and the bytes
after it, or 'Nothing' while it has not all come.
-}
readAnswer :: ByteString -> Either HelloFailure (Maybe (Agreed, ByteString))
readAnswer bytes = do
    afterMagic <- framed (takeMagic bytes)
    case afterMagic of
        Nothing -> pure Nothing
        Just rest -> do
            first <- framed (takeFrame helloCap rest)
            case first of
                Nothing -> pure Nothing
                Just (frame, afterAnswer) -> answer frame afterAnswer
  where
    framed :: Either FrameError b -> Either HelloFailure b
    framed = either (Left . AnswerFrame) Right
    answer :: Frame -> ByteString -> Either HelloFailure (Maybe (Agreed, ByteString))
    answer frame afterAnswer
        | frameNumber frame == frameType (Proxy @HelloRefused) =
            Left . Refused . helloRefusedReason =<< framed (frameMessage frame)
        | otherwise = do
            HelloAck{helloAckMajor, helloAckMinor} <- framed (frameMessage frame)
            if listed helloAckMajor helloAckMinor
                then start helloAckMajor helloAckMinor afterAnswer
                else Left (NotListed helloAckMajor helloAckMinor)
    start :: Word32 -> Word32 -> ByteString -> Either HelloFailure (Maybe (Agreed, ByteString))
    start major minor afterAnswer = do
        next <- framed (takeFrame frameCap afterAnswer)
        case next of
            Nothing -> pure Nothing
            Just (frame, rest)
                | frameNumber frame /= frameType (Proxy @SessionStart) -> Left (NoSessionStart (frameNumber frame))
                | otherwise -> do
                    session <- framed (frameMessage frame)
                    pure (Just (Agreed major minor session, rest))
    listed :: Word32 -> Word32 -> Bool
    listed major minor =
        any (\v -> helloVersionMajor v == major && minor <= helloVersionMaxMinor v) ourVersions

{- | Send the WM's hello and read the compositor's answer: the version
both sides agreed on, and what the compositor sent after its answer.
-}
exchangeHello :: (WmSocket :> es) => Eff es (Either HelloFailure (Agreed, ByteString))
exchangeHello = sendBytes helloBytes *> go mempty
  where
    go :: (WmSocket :> es) => ByteString -> Eff es (Either HelloFailure (Agreed, ByteString))
    go input = case readAnswer input of
        Left failure -> pure (Left failure)
        Right (Just agreed) -> pure (Right agreed)
        Right Nothing -> receive >>= maybe (pure (Left AnswerEnded)) (go . (input <>))

{- | What the WM reports before it exits: the fact, both sides' versions as
far as it knows them, and what to do next.
-}
failureMessage :: HelloFailure -> Text
failureMessage failure = case failure of
    -- The frame's fault is for the log, not for this message.
    AnswerFrame _ -> "the compositor's answer to the hello cannot be read. This WM speaks " <> ours <> ". " <> next
    -- The reason names both sides' versions and what to do next.
    Refused reason -> "the compositor refused this WM: " <> reason
    NotListed major minor -> "the compositor agreed on protocol " <> version major minor <> ", which this WM, speaking " <> ours <> ", never offered. " <> next
    NoSessionStart _ -> "the compositor's answer to the hello has no session start after it. This WM speaks " <> ours <> ". " <> next
    AnswerEnded -> "the compositor closed the WM's socket before it answered the hello. This WM speaks " <> ours <> ". " <> next
  where
    -- The WM cannot know the restart chord, so it names it in words. The
    -- chord rebuilds the config and restarts the WM. Restarting the
    -- session covers an updated wmonad. The two version commands name
    -- the installed and the running compositor's versions.
    next :: Text
    next = "If wmonad was updated, restart the session; otherwise press the restart chord to rebuild the config and restart the WM. Compare the installed and the running compositor's versions with `wmonad version` and `wmonad msg version`."
    ours :: Text
    ours = "protocol " <> Text.intercalate ", " [version (helloVersionMajor v) (helloVersionMaxMinor v) | v <- ourVersions]
    version :: Word32 -> Word32 -> Text
    version major minor = Text.pack (show major) <> "." <> Text.pack (show minor)
