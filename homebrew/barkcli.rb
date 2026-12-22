class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.120"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.120/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "87f2c1d46b1841a887048a11b24da3e1841ff0394684e87efb727494d0a0fb12"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.120/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "d2d7e343c7502315ab728824620120bd98959571d1233361ba569171d7528fde"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.120/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "6ee4ce27c3233b06f4bf150b111ea4af5ad7b12e672bf3307836a13c02e65f01"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.120/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "d70b68945da7f62a6cf2d9ae01e6905c44b3d45fe6f317d565d3ab1716fa2530"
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
