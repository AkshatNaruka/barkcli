class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.77"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.77/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "d594ec5b233b7c10e4b74d9bc265116ca0180546eb54e34aeabcac5062576cc5"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.77/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "e0ab1892e4aec1d879ce152a4ea84e3a935b5f9c2c1324ea404b8e666f92ff0c"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.77/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "a66d34961fa113831dbfcbfc290b61f0135285c02abfc1ae0045f094508ed78c"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.77/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "d3c1b3290c450f07931d80b7ffa8fc1b56c43dc1ef2719d55e137e488d95ac9b"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
