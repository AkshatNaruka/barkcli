class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.119"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.119/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "4829141bb76fd1552b5f037ecfe744276c41ffcae38b9b1414a3bf8a1dbfcb3f"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.119/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "8c1e10927ee5edf78c7710d49852617acbb445f7f81fab287c6f8ebcf8fc0bec"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.119/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "ce4010c3db6ca8d6ab297d5c7a8a656f00307962122845c4c8b8eca1e096df4a"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.119/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "bca839f9e4e3f03f15523684cac00f17099efe447b99f7b55f5c6910c8f9f40b"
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
