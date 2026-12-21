class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.97"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.97/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "624da7e28b21c434d801d6b8691d684a6275f417def99112841c9062db200607"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.97/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "f10512ceb590204e9d75d03bc6acd77eba0c7064b9380a0fc2e37ea071afbd57"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.97/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "2e044a93bcee9dc9c40a99b708b8ab29533260c0a164779c06bd9b7291b0ab96"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.97/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "f9d67d470cb7bd656b0ab97a4535d320bd6104dc5a5c06f488b4e8368152a040"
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
